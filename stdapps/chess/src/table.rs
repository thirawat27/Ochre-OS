//! What the games have in common: the board that fits the window, the tools in the title bar, the
//! plate that tells how a game ended, a clock that stops, and keys that work in any language.
//!
//! The other games include this file by its path, so each of them only uses a part of it.
#![allow(dead_code)]

use std::time::Duration;

use alovira::access::{AccessNode, Role};
use alovira::input::Event;
use alovira::prelude::*;
use alovira::{Command, Key, Outline, Painter, icons, kit};

/// Between the edge of the window and the board.
pub const MARGIN: f32 = 16.0;

/// A board of equal squares, as large as it fits, on whole pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Board {
    pub rect: Rect,
    /// Side of a square.
    pub cell: f32,
    pub columns: usize,
    pub rows: usize,
}

/// Corners of a board.
pub const ROUND: Corners = Corners::Round(10.0);

impl Board {
    /// The shape of the board, to keep the squares in its corners inside of it.
    pub fn outline(&self) -> Outline {
        Outline::new(self.rect, ROUND)
    }

    pub fn fit(room: Rect, columns: usize, rows: usize) -> Self {
        let cell = (room.width() / columns as f32).min(room.height() / rows as f32).floor().max(4.0);
        let size = vec2(cell * columns as f32, cell * rows as f32);
        let min = room.center() - size * 0.5;
        Self { rect: Rect::from_min_size(vec2(min.x.round(), min.y.round()), size), cell, columns, rows }
    }

    pub fn place(&self, column: usize, row: usize) -> Rect {
        self.at(column as f32, row as f32)
    }

    /// The same for something between two squares.
    pub fn at(&self, column: f32, row: f32) -> Rect {
        rect(self.rect.min.x + column * self.cell, self.rect.min.y + row * self.cell, self.cell, self.cell)
    }

    /// Column and row at a point.
    pub fn square(&self, p: Vec2) -> Option<(usize, usize)> {
        let d = (p - self.rect.min) / self.cell;
        let (x, y) = (d.x.floor(), d.y.floor());
        (x >= 0.0 && y >= 0.0 && x < self.columns as f32 && y < self.rows as f32).then_some((x as usize, y as usize))
    }

    /// The tray that the board lies in.
    pub fn tray(&self, ui: &mut Ui) {
        let (r, fill, edge) = (self.rect.expand(8.0), ui.surface.fill(), ui.surface.separator());
        let corners = ui.ctx.theme.corners(16.0, r.size());
        ui.painter().fill(r, corners, fill);
        ui.painter().stroke(r, corners, 1.0, edge);
    }
}

/// Light and dark squares, in a calm shade of the accent color.
pub fn squares(theme: &Theme) -> [Color; 2] {
    let [h, s, _] = theme.accent.to_hsv();
    // A gray accent gives a gray board.
    let s = s.min(0.75);
    if theme.dark {
        [Color::from_hsv(h, 0.26 * s, 0.66), Color::from_hsv(h, 0.55 * s, 0.40)]
    } else {
        [Color::from_hsv(h, 0.14 * s, 0.97), Color::from_hsv(h, 0.52 * s, 0.80)]
    }
}

/// Colors that are easy to tell apart and equally strong. They start from the accent color.
pub fn hues<const N: usize>(theme: &Theme) -> [Color; N] {
    let from = theme.accent.to_hsv()[0];
    let (s, v) = if theme.dark { (0.56, 0.86) } else { (0.62, 0.82) };
    std::array::from_fn(|i| Color::from_hsv(from + i as f32 / N as f32, s, v))
}

/// A choice in the title bar, such as the level.
pub struct Choice<'a> {
    pub name: &'a str,
    pub options: &'a [&'a str],
    pub chosen: usize,
}

/// Something else to do.
pub struct Tool<'a> {
    pub icon: Icon,
    pub name: &'a str,
    pub keys: &'a str,
    pub on: bool,
}

/// What the user did in the title bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    New,
    Undo,
    /// Option of a choice, by their places.
    Choose(usize, usize),
    Tool(usize),
}

/// What the title bar of a game holds.
#[derive(Default)]
pub struct Tools<'a> {
    /// Score, time and the like: name and value.
    pub figures: &'a [(&'a str, String)],
    pub choices: &'a [Choice<'a>],
    pub more: &'a [Tool<'a>],
    /// Whether there is something to undo. `None` where that does not exist.
    pub undo: Option<bool>,
}

impl Tools<'_> {
    pub fn show(&self, ui: &mut Ui) -> Option<Act> {
        let small = kit::is_narrow(ui);
        if !small {
            figures(ui, self.figures);
        }
        ui.row_right(|ui| {
            let mut act = None;
            // The row runs from the right edge once its width is known, and still reads from left to right.
            let icons = 34.0 * (self.more.len() + 1 + usize::from(self.undo.is_some())) as f32;
            let style = ui.ctx.theme.body();
            let wide: f32 = self.choices.iter().map(|c| ui.layout_text(c.options[c.chosen], &style, None).size.x + 58.0).sum();
            if wide + icons > ui.available_width() {
                self.menu(ui, &mut act);
            } else {
                for (i, c) in self.choices.iter().enumerate() {
                    MenuButton::new(c.options[c.chosen]).name(c.name).chevron().show(ui, |ui| options(ui, i, c, &mut act));
                }
                for (i, t) in self.more.iter().enumerate() {
                    let b = Button::icon_only(t.icon).clear().small().id(("tool", i));
                    if ui.enabled(t.on, |ui| ui.add(b).tooltip(ui, &hint(t.name, t.keys)).clicked) {
                        act = Some(Act::Tool(i));
                    }
                }
            }
            if let Some(on) = self.undo {
                let b = Button::icon_only(icons::UNDO).clear().small().id("undo");
                if ui.enabled(on, |ui| ui.add(b).tooltip(ui, &hint(tr("Undo"), "Ctrl+Z")).clicked) {
                    act = Some(Act::Undo);
                }
            }
            let b = Button::icon_only(icons::REFRESH).clear().small().id("new");
            if ui.add(b).tooltip(ui, &hint(tr("New game"), "N")).clicked {
                act = Some(Act::New);
            }
            act
        })
        .inner
    }

    /// Everything that has no room in one menu.
    fn menu(&self, ui: &mut Ui, act: &mut Option<Act>) {
        if self.choices.is_empty() && self.more.is_empty() {
            return;
        }
        MenuButton::icon_only(Icon::Sliders).name(tr("Options")).show(ui, |ui| {
            for (i, c) in self.choices.iter().enumerate() {
                ui.caption(c.name);
                options(ui, i, c, act);
            }
            for (i, t) in self.more.iter().enumerate().filter(|t| t.1.on) {
                if ui.add(MenuItem::new(t.name).icon(t.icon).shortcut(t.keys)).clicked {
                    *act = Some(Act::Tool(i));
                }
            }
        });
    }
}

fn options(ui: &mut Ui, i: usize, c: &Choice, act: &mut Option<Act>) {
    ui.keyed(i, |ui| {
        for (k, o) in c.options.iter().enumerate() {
            if ui.add(MenuItem::new(*o).checked(k == c.chosen)).clicked {
                *act = Some(Act::Choose(i, k));
            }
        }
    });
}

fn hint(name: &str, keys: &str) -> String {
    if keys.is_empty() { name.into() } else { format!("{name} ({keys})") }
}

/// Names and values side by side: "Score 120  Best 400".
pub fn figures(ui: &mut Ui, all: &[(&str, String)]) {
    let (small, strong) = (ui.ctx.theme.caption(), ui.ctx.theme.body().weight(Weight::Bold));
    for (name, value) in all {
        let (n, v) = (ui.layout_text(name, &small, None), ui.layout_text(value, &strong, None));
        let height = v.size.y.max(n.size.y);
        // Room for one more digit, so that the rest does not jump all the time.
        let r = ui.allocate(vec2(n.size.x + 6.0 + v.size.x.max(18.0) + 8.0, height));
        let (faint, ink) = (ui.surface.secondary(), ui.surface.text());
        ui.painter().text(vec2(r.min.x, r.min.y + 0.5 * (height - n.size.y)), &n, faint);
        ui.painter().text(vec2(r.min.x + n.size.x + 6.0, r.min.y + 0.5 * (height - v.size.y)), &v, ink);
        let id = ui.name(name);
        ui.describe(|| AccessNode::new(id, Role::Label, r, *name).value(value.as_str()));
    }
}

/// The room for the board. In a narrow window the figures stand above it instead of in the title bar.
pub fn room(ui: &mut Ui, all: &[(&str, String)]) -> Rect {
    let mut room = ui.area();
    if kit::is_narrow(ui) && !all.is_empty() {
        let id = ui.id().with("figures");
        ui.at(id, rect(room.min.x + 8.0, room.min.y + 6.0, room.width() - 16.0, 22.0), |ui| {
            ui.spacing = 14.0;
            ui.row_centered(|ui| figures(ui, all));
        });
        room.min.y += 26.0;
    }
    room.shrink(MARGIN)
}

/// How a game stands when it does not go on: over, or a pause.
pub struct Plate<'a> {
    pub icon: Icon,
    pub title: &'a str,
    pub text: &'a str,
    pub button: &'a str,
}

impl Plate<'_> {
    /// Shows it at the lower edge of a part of the window. Returns whether the button was clicked.
    pub fn show(&self, ui: &mut Ui, room: Rect) -> bool {
        let id = ui.id().with(("plate", self.title));
        // The last move shows first.
        let t = ui.ctx.play(id, &Track::new(0.0).wait(0.15).to(1.0, 0.22, Easing::OUT));
        let title = TextStyle::new(ui.ctx.theme.body_size + 4.0).weight(Weight::Bold);
        let (body, strong) = (ui.ctx.theme.body(), ui.ctx.theme.body().weight(Weight::Semibold));
        let button = ui.layout_text(self.button, &strong, None).size.x + 40.0;
        let most = (room.width() - 16.0).clamp(160.0, 520.0);
        let beside = most >= button + 260.0;
        let inner = if beside { most - button - 76.0 } else { most - 64.0 };
        let title = ui.layout_text(self.title, &title, Some(inner));
        let text = ui.layout_text(self.text, &body, Some(inner));
        let words = title.size.y + if self.text.is_empty() { 0.0 } else { 2.0 + text.size.y };
        let control = ui.ctx.theme.control_height;
        let height = 28.0 + if beside { words.max(control) } else { words + 12.0 + control };
        let width = if beside { (76.0 + title.size.x.max(text.size.x) + button).min(most) } else { most };
        let r = rect((room.center().x - 0.5 * width).round(), (room.max.y - 12.0 - height + 14.0 * (1.0 - t)).round(), width, height);
        let content = ui.ctx.theme.content();
        let (corners, back) = (ui.ctx.theme.corners(16.0, r.size()), paper(&ui.ctx.theme));
        let accent = ui.ctx.theme.accent;
        ui.interact(id.with("under"), r, Sense::Hover);
        ui.faded(t, |ui| {
            ui.on_surface(content, |ui| {
                let (ink, faint, edge) = (ui.surface.text(), ui.surface.secondary(), ui.surface.separator());
                let mut p = ui.painter();
                p.shadow(r, corners, 26.0, Color::BLACK.alpha(0.28));
                p.fill(r, corners, back);
                p.stroke(r, corners, 1.0, edge);
                let top = if beside { r.min.y + 0.5 * (height - words) } else { r.min.y + 14.0 };
                p.icon(vec2(r.min.x + 30.0, top + 0.5 * words.min(40.0)), 24.0, self.icon, accent);
                p.text(vec2(r.min.x + 52.0, top), &title, ink);
                p.text(vec2(r.min.x + 52.0, top + title.size.y + 2.0), &text, faint);
                let place = if beside {
                    rect(r.max.x - button - 14.0, r.min.y + 0.5 * (height - control), button, control)
                } else {
                    rect(r.min.x + 14.0, r.max.y - 14.0 - control, width - 28.0, control)
                };
                ui.at(id.with("button"), place, |ui| ui.add(Button::new(self.button).prominent().width(place.width())).tooltip(ui, "Enter").clicked).inner
            })
        })
    }
}

/// The keys that were pressed for the game. Letters are those of the American keyboard, whatever
/// language it types. What belongs to a widget or a dialog stays there.
pub fn keys(ui: &mut Ui) -> Vec<Key> {
    let m = ui.ctx.input.modifiers;
    if !ui.ctx.has_keyboard() || m.command || m.alt {
        return Vec::new();
    }
    let used = ui.ctx.focus().is_some();
    let mut own = Vec::new();
    for k in ui.ctx.input.take_keys() {
        match k {
            Key::Escape | Key::Tab => ui.ctx.input.apply(&Event::Key(k), 0.0),
            Key::Enter | Key::Space if used => ui.ctx.input.apply(&Event::Key(k), 0.0),
            Key::Char(c) => own.push(Key::Char(latin(c))),
            k => own.push(k),
        }
    }
    own
}

/// The key of a Thai letter (Kedmanee), as on an American keyboard.
pub fn latin(c: char) -> char {
    const THAI: &str = "ๅ/-ภถุึคตจขชๆไำพะัีรนยฟหกดเ้่าสผปแอิืทมใ";
    const AMERICAN: &str = "1234567890-=qwertyuiopasdfghjklzxcvbnm,.";
    let c = c.to_ascii_lowercase();
    if c.is_ascii() {
        return c;
    }
    THAI.chars().position(|t| t == c).and_then(|i| AMERICAN.chars().nth(i)).unwrap_or(c)
}

/// Closes the window with Escape, unless that closes something in it.
pub fn leave(ui: &mut Ui) {
    if ui.ctx.take_escape() {
        ui.ctx.command(Command::Close);
    }
}

/// The step of an arrow key, or of W, A, S and D: column and row.
pub fn arrow(k: Key) -> Option<(i32, i32)> {
    Some(match k {
        Key::Left | Key::Char('a') => (-1, 0),
        Key::Right | Key::Char('d') => (1, 0),
        Key::Up | Key::Char('w') => (0, -1),
        Key::Down | Key::Char('s') => (0, 1),
        _ => return None,
    })
}

/// The digit on a key. A Thai keyboard has other signs on two of these keys.
pub fn digit(k: Key) -> Option<u8> {
    match k {
        Key::Char('/') => Some(2),
        Key::Char('-') => Some(3),
        Key::Char(c) => c.to_digit(10).map(|d| d as u8),
        _ => None,
    }
}

/// What a board or a card is made of, light or dark.
pub fn paper(theme: &Theme) -> Color {
    if theme.dark { Color::hex(0x2b2b31) } else { Color::WHITE }
}

/// A key on the screen, for something that a key of the keyboard does too. The caller draws on it.
pub fn button(ui: &mut Ui, id: Id, r: Rect, name: &str, on: bool, chosen: bool) -> Response {
    let mut hit = ui.interact(id, r, if on { Sense::Click } else { Sense::Hover });
    hit.clicked &= on;
    let (accent, edge) = (ui.ctx.theme.accent, ui.surface.separator());
    let mut fill = paper(&ui.ctx.theme);
    if chosen {
        fill = fill.lerp(accent, 0.35);
    }
    if on && hit.hovered {
        fill = fill.lerp(accent, if hit.held { 0.3 } else { 0.12 });
    }
    let r = if hit.held { r.shrink(1.0) } else { r };
    let corners = Corners::Smooth((0.24 * r.height()).min(12.0));
    let fill = if on { fill } else { fill.alpha(0.45) };
    ui.painter().fill(r, corners, fill);
    ui.painter().stroke(r, corners, 1.0, edge);
    ui.describe(|| AccessNode::new(id, Role::Button, r, name));
    hit
}

/// Text in the middle of a place, at a size.
pub fn label(ui: &mut Ui, r: Rect, text: &str, size: f32, weight: Weight, color: Color, scale: f32) {
    let l = ui.layout_text(text, &TextStyle::new(size).weight(weight), None);
    ui.painter().text_centered(r, &l, color, scale);
}

/// A filled circle. Capsules that are square but for the last digit come out with sharp corners.
pub fn dot(p: &mut Painter, center: Vec2, size: f32, color: Color) {
    p.fill(Rect::from_center_size(center, Vec2::splat(size)), Corners::Round(0.5 * size), color);
}

/// Something new grows to its size: 0 to 1, a little more on the way. `id` is new for each thing.
pub fn pop(ui: &mut Ui, id: Id) -> f32 {
    ui.ctx.play(id, &Track::new(0.6).to(1.08, 0.09, Easing::OUT).to(1.0, 0.09, Easing::IN_OUT))
}

/// Marks the square that the keys are on.
pub fn mark(ui: &mut Ui, r: Rect) {
    let accent = ui.ctx.theme.accent;
    let r = r.shrink(1.5);
    ui.painter().stroke(r, Corners::Smooth(0.16 * r.width()), 3.0, accent);
}

/// Follows a point, or is there at once when the system has its effects off.
pub fn glide(ui: &mut Ui, id: Id, to: Vec2, motion: Motion) -> Vec2 {
    if ui.ctx.theme.reduce_motion { to } else { ui.ctx.animate_vec2(id, to, motion) }
}

/// The same for a number.
pub fn ease(ui: &mut Ui, id: Id, to: f32, motion: Motion) -> f32 {
    if ui.ctx.theme.reduce_motion { to } else { ui.ctx.animate(id, to, motion) }
}

/// Time that only passes while it runs, in milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Watch {
    before: u64,
    since: Option<u64>,
}

impl Watch {
    pub fn run(&mut self, now: u64) {
        self.since.get_or_insert(now);
    }

    pub fn stop(&mut self, now: u64) {
        self.before = self.read(now);
        self.since = None;
    }

    pub fn is_running(&self) -> bool {
        self.since.is_some()
    }

    pub fn read(&self, now: u64) -> u64 {
        self.before + self.since.map_or(0, |s| now.saturating_sub(s))
    }

    /// Asks for a frame when the next second is full.
    pub fn tick(&self, ui: &mut Ui, now: u64) {
        if self.is_running() {
            ui.ctx.request_repaint_after(Duration::from_millis(1000 - self.read(now) % 1000));
        }
    }
}

/// Minutes and seconds: "2:05".
pub fn minutes(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

pub fn now() -> u64 {
    rt::time::uptime_ms()
}

/// A number that nobody can guess, to begin a game with.
pub fn seed() -> u64 {
    let mut b = [0u8; 8];
    rt::random_fill(&mut b);
    u64::from_le_bytes(b) | 1
}

/// Numbers for a game, not for secrets (xorshift64*).
#[derive(Clone, Debug)]
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    pub fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            let j = self.below(i + 1);
            v.swap(i, j);
        }
    }
}

/// The best results of a game: numbers in a small file, one per line.
pub fn read_best(path: &str, count: usize) -> Vec<Option<u64>> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    parse_best(&text, count)
}

fn parse_best(text: &str, count: usize) -> Vec<Option<u64>> {
    let mut all: Vec<Option<u64>> = text.lines().take(count).map(|l| l.trim().parse().ok()).collect();
    all.resize(count, None);
    all
}

/// Keeps them. A game goes on when the disk is full, so nobody hears about that.
pub fn write_best(path: &str, best: &[Option<u64>]) {
    let lines: Vec<String> = best.iter().map(|b| b.map_or("-".into(), |b| b.to_string())).collect();
    _ = std::fs::write(path, lines.join("\n") + "\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_board_fits_and_knows_its_squares() {
        let b = Board::fit(rect(10.0, 20.0, 415.0, 300.0), 8, 8);
        assert_eq!((b.cell, b.rect.width()), (37.0, 296.0));
        for (x, y) in [(0, 0), (7, 0), (3, 5), (7, 7)] {
            assert_eq!(b.square(b.place(x, y).center()), Some((x, y)));
        }
        assert_eq!([b.square(b.rect.min - vec2(0.5, 0.0)), b.square(b.rect.max)], [None, None]);
        assert!(Board::fit(rect(0.0, 0.0, 0.0, 0.0), 8, 8).cell > 0.0, "a window without room");
    }

    #[test]
    fn letters_work_on_a_thai_keyboard() {
        assert_eq!(['ฟ', 'ห', 'ก', 'ไ', 'ื', 'ๅ', 'ต', 'N', 'z'].map(latin), ['a', 's', 'd', 'w', 'n', '1', '9', 'n', 'z']);
    }

    #[test]
    fn a_watch_only_counts_while_it_runs() {
        let mut w = Watch::default();
        assert_eq!(w.read(500), 0);
        w.run(1000);
        w.run(2000);
        assert_eq!(w.read(2500), 1500);
        w.stop(3000);
        assert_eq!((w.read(9000), w.is_running()), (2000, false));
        w.run(10_000);
        assert_eq!(minutes(w.read(133_000)), "2:05");
    }

    #[test]
    fn best_results_survive_nonsense() {
        assert_eq!(parse_best("12\n-\n7\n99\n", 3), [Some(12), None, Some(7)]);
        assert_eq!(parse_best("x\u{0}\n-5", 3), [None, None, None]);
        assert_eq!(parse_best("40", 1), [Some(40)], "as older versions wrote it");
    }
}
