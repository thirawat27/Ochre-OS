//! Sudoku: fill the grid so that every row, column and box holds 1 to 9 once. The puzzles are made
//! here, in three levels, and each has exactly one solution.

mod command;
mod grid;
#[path = "../../chess/src/table.rs"]
mod table;

use std::sync::mpsc::{Receiver, Sender, channel};

use alovira::prelude::*;
use alovira::{Key, icons, waker};

use grid::{Grid, LEVELS, box_of, generate, is_conflict, sees};
use table::{Act, Board, Choice, Plate, Tool, Tools, Watch, now};

/// Width of the column with the digits.
const SIDE: f32 = 236.0;
const BEST: &str = "/home/.sudoku";

pub fn log(s: &str) {
    rt::log(&format!("sudoku: {s}"));
}

/// Everything that undo brings back.
#[derive(Clone)]
struct State {
    level: usize,
    givens: Grid,
    solution: Grid,
    cells: Grid,
    /// What the user wrote small into a cell: bit 1 for digit 1, and so on.
    notes: [u16; 81],
    hints: u32,
}

struct Sudoku {
    now: State,
    past: Vec<State>,
    cursor: usize,
    /// Digits are written small, as notes.
    noting: bool,
    /// Mistakes are shown until the next change.
    checked: bool,
    won: bool,
    record: bool,
    watch: Watch,
    best: Vec<Option<u64>>,
    /// The cell that changed last, and how often something changed: for the movement.
    changed: (usize, u64),
    /// A puzzle is being made for this level.
    making: Option<usize>,
    puzzles: (Sender<State>, Receiver<State>),
}

impl State {
    fn new(level: usize, givens: Grid, solution: Grid) -> Self {
        Self { level, givens, solution, cells: givens, notes: [0; 81], hints: 0 }
    }

    /// Writes a digit, or clears with 0. The notes beside it that it rules out go away.
    fn write(&mut self, i: usize, d: u8) {
        self.cells[i] = d;
        self.notes[i] = 0;
        if d != 0 {
            for j in (0..81).filter(|&j| sees(i, j)) {
                self.notes[j] &= !(1 << d);
            }
        }
    }

    /// How many of a digit are still missing.
    fn missing(&self, d: u8) -> usize {
        9usize.saturating_sub(self.cells.iter().filter(|&&c| c == d).count())
    }

    fn is_wrong(&self, i: usize, checked: bool) -> bool {
        is_conflict(&self.cells, i) || (checked && self.cells[i] != 0 && self.cells[i] != self.solution[i])
    }
}

impl Sudoku {
    fn new() -> Self {
        let mut s = Self {
            now: State::new(0, [0; 81], [0; 81]),
            past: Vec::new(),
            cursor: 40,
            noting: false,
            checked: false,
            won: false,
            record: false,
            watch: Watch::default(),
            best: table::read_best(BEST, LEVELS.len()),
            changed: (0, 0),
            making: None,
            puzzles: channel(),
        };
        s.start(0);
        s
    }

    /// Makes a new puzzle. That takes a while on a slow computer.
    fn start(&mut self, level: usize) {
        if self.making.replace(level).is_some() {
            return;
        }
        let tell = self.puzzles.0.clone();
        std::thread::spawn(move || {
            let (puzzle, solution) = generate(table::seed(), LEVELS[level].1);
            _ = tell.send(State::new(level, puzzle, solution));
            waker().wake();
        });
    }

    fn receive(&mut self) {
        let Ok(new) = self.puzzles.1.try_recv() else { return };
        let level = new.level;
        // Somebody chose another level in the meantime.
        if let Some(wanted) = self.making.take().filter(|w| *w != level) {
            return self.start(wanted);
        }
        let old = std::mem::replace(&mut self.now, new);
        // A new game by mistake can be undone. What is solved is over.
        self.past.clear();
        if !self.won && old.cells != old.givens {
            self.past.push(old);
        }
        (self.checked, self.won, self.watch) = (false, false, Watch::default());
        self.changed.1 += 1;
        log(&format!("new {} game", LEVELS[level].0));
    }

    fn remember(&mut self) {
        self.past.push(self.now.clone());
        self.checked = false;
        self.changed = (self.cursor, self.changed.1 + 1);
    }

    fn is_locked(&self) -> bool {
        self.won || self.making.is_some()
    }

    fn enter(&mut self, d: u8, note: bool) {
        let i = self.cursor;
        if self.now.givens[i] != 0 || self.is_locked() {
            return;
        }
        if note && d != 0 {
            if self.now.cells[i] == 0 {
                self.remember();
                self.now.notes[i] ^= 1 << d;
            }
        } else if self.now.cells[i] != d || self.now.notes[i] != 0 {
            self.remember();
            self.now.write(i, d);
            self.finish();
        }
    }

    fn finish(&mut self) {
        if self.now.cells != self.now.solution {
            return;
        }
        self.won = true;
        self.watch.stop(now());
        let time = self.watch.read(now()) / 1000;
        let best = &mut self.best[self.now.level];
        self.record = self.now.hints == 0 && best.is_none_or(|b| time < b);
        if self.record {
            *best = Some(time);
            table::write_best(BEST, &self.best);
        }
        log("solved");
        alovira::sound::play("done");
    }

    /// Fills the next cell that is empty or wrong.
    fn hint(&mut self) {
        let next = (0..81).map(|k| (self.cursor + k) % 81).find(|&i| self.now.cells[i] != self.now.solution[i]);
        if let Some(i) = next.filter(|_| !self.is_locked()) {
            self.cursor = i;
            self.remember();
            self.now.write(i, self.now.solution[i]);
            self.now.hints += 1;
            self.finish();
        }
    }

    fn check(&mut self, ui: &mut Ui) {
        if self.is_locked() {
            return;
        }
        self.checked = true;
        let wrong = (0..81).filter(|&i| self.now.is_wrong(i, true)).count();
        if wrong == 0 {
            ui.toast(tr("No mistakes so far"));
        } else {
            ui.toast(format!("{}: {wrong}", tr("Mistakes")));
        }
    }

    fn undo(&mut self) {
        if let Some(s) = self.past.pop().filter(|_| !self.is_locked()) {
            let i = (0..81).find(|&i| s.cells[i] != self.now.cells[i] || s.notes[i] != self.now.notes[i]);
            if s.givens == self.now.givens {
                self.cursor = i.unwrap_or(self.cursor);
            }
            // Help that was given stays given.
            let hints = self.now.hints.max(s.hints);
            self.now = State { hints, ..s };
            self.checked = false;
        }
    }

    fn act(&mut self, a: Act, ui: &mut Ui) {
        match a {
            Act::New => self.start(self.now.level),
            Act::Undo => self.undo(),
            Act::Choose(_, level) => self.start(level),
            Act::Tool(0) => self.hint(),
            Act::Tool(1) => self.check(ui),
            Act::Tool(_) => self.noting = !self.noting,
        }
    }

    fn keys(&mut self, ui: &mut Ui) {
        if ui.ctx.has_keyboard() && ui.ctx.input.take_shortcut('z') {
            self.undo();
        }
        table::leave(ui);
        for k in table::keys(ui) {
            if let Some((dx, dy)) = table::arrow(k) {
                let (x, y) = ((self.cursor % 9) as i32, (self.cursor / 9) as i32);
                self.cursor = ((y + dy).rem_euclid(9) * 9 + (x + dx).rem_euclid(9)) as usize;
                continue;
            }
            match k {
                Key::Enter if self.won => self.start(self.now.level),
                Key::Backspace | Key::Delete => self.enter(0, false),
                Key::Space => self.noting = !self.noting,
                Key::Char('n') => self.start(self.now.level),
                Key::Char('h') => self.hint(),
                Key::Char('c') => self.check(ui),
                _ => {
                    if let Some(d) = table::digit(k) {
                        self.enter(d, self.noting);
                    }
                }
            }
        }
    }

    fn figures(&self) -> Vec<(&'static str, String)> {
        let mut all = vec![(tr("Time"), table::minutes(self.watch.read(now())))];
        if let Some(b) = self.best[self.now.level] {
            all.push((tr("Best"), table::minutes(1000 * b)));
        }
        all
    }
}

impl Program for Sudoku {
    fn header(&mut self, ui: &mut Ui) {
        let levels = [tr("Easy"), tr("Medium"), tr("Hard")];
        let on = !self.is_locked();
        let more = [Tool { icon: icons::LIGHT_BULB, name: tr("Hint"), keys: "H", on }, Tool { icon: icons::CHECK, name: tr("Check"), keys: "C", on }];
        let choices = [Choice { name: tr("Level"), options: &levels, chosen: self.making.unwrap_or(self.now.level) }];
        let tools = Tools { figures: &self.figures(), choices: &choices, more: &more, undo: Some(on && !self.past.is_empty()) };
        if let Some(a) = tools.show(ui) {
            self.act(a, ui);
        }
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.receive();
        self.keys(ui);
        // Time counts while somebody can play.
        if ui.ctx.input.focused && !self.is_locked() {
            self.watch.run(now());
        } else {
            self.watch.stop(now());
        }
        self.watch.tick(ui, now());
        let room = table::room(ui, &self.figures());
        let beside = room.width() >= room.height() + 150.0;
        let pad;
        let place = if beside {
            // Both stay together in the middle of a very wide window.
            let left = (0.5 * (room.width() - room.height() - SIDE - 24.0)).max(0.0);
            let side = SIDE.min(room.width() - room.height() - 8.0);
            pad = rect(room.max.x - left - side, room.min.y, side, room.height());
            rect(room.min.x + left, room.min.y, room.width() - 2.0 * left - side - 24.0, room.height())
        } else {
            let high = ((room.width() - 40.0) / 11.0).clamp(30.0, 48.0);
            pad = rect(room.min.x, room.max.y - high + 6.0, room.width(), high);
            rect(room.min.x, room.min.y, room.width(), room.height() - high - 8.0)
        };
        let mut board = Board::fit(place, 9, 9);
        let mut pad = pad;
        if !beside {
            // In a tall window the keys stay close to the board.
            let spare = pad.min.y - board.rect.max.y - 16.0;
            board.rect = board.rect.translate(vec2(0.0, (0.25 * spare).round()));
            pad = pad.translate(vec2(0.0, board.rect.max.y + 16.0 - pad.min.y));
        }
        self.board(ui, &board);
        self.pad(ui, pad, beside);
        if self.won {
            let time = table::minutes(self.watch.read(now()));
            let mut text = format!("{}: {time}", tr("Your time"));
            if self.record {
                text = format!("{text} · {}", tr("a new best"));
            } else if self.now.hints > 0 {
                text = format!("{text} · {}: {}", tr("hints"), self.now.hints);
            }
            let plate = Plate { icon: icons::TROPHY, title: tr("Solved!"), text: &text, button: tr("New game") };
            if plate.show(ui, place) {
                self.start(self.now.level);
            }
        }
    }
}

impl Sudoku {
    fn board(&mut self, ui: &mut Ui, board: &Board) {
        board.tray(ui);
        let id = ui.id().with("board");
        let hit = ui.interact(id, board.rect, Sense::Press);
        if let Some((x, y)) = hit.pointer.filter(|_| hit.pressed).and_then(|p| board.square(p)) {
            self.cursor = y * 9 + x;
        }
        let (paper, accent, danger) = (table::paper(&ui.ctx.theme), ui.ctx.theme.accent, ui.ctx.theme.danger);
        let (ink, faint) = (ui.surface.text(), ui.surface.secondary());
        let own = if ui.ctx.theme.dark { accent.lerp(Color::WHITE, 0.35) } else { accent.lerp(Color::BLACK, 0.3) };
        let c = board.cell;
        ui.painter().fill(board.rect, table::ROUND, paper);
        let wait = self.making.is_some();
        let same = self.now.cells[self.cursor];
        for i in 0..81 {
            let r = board.place(i % 9, i / 9);
            let d = self.now.cells[i];
            let tint = if wait {
                0.0
            } else if i == self.cursor {
                0.42
            } else if same != 0 && d == same {
                0.26
            } else if i / 9 == self.cursor / 9 || i % 9 == self.cursor % 9 || box_of(i) == box_of(self.cursor) {
                0.08
            } else {
                0.0
            };
            if tint > 0.0 {
                ui.painter().inside(board.outline()).fill(r, Corners::Sharp, paper.lerp(accent, tint));
            }
            if d == 0 {
                for n in (1..=9u8).filter(|n| self.now.notes[i] & (1 << n) != 0) {
                    let at = Rect::from_center_size(r.min + vec2(((n - 1) % 3) as f32 + 0.6, ((n - 1) / 3) as f32 + 0.6) * (c / 3.2), Vec2::splat(c / 3.2));
                    let weight = if n == same { Weight::Bold } else { Weight::Regular };
                    table::label(ui, at, &n.to_string(), (0.25 * c).max(7.0), weight, if n == same { own } else { faint }, 1.0);
                }
                continue;
            }
            let given = self.now.givens[i] != 0;
            let wrong = self.now.is_wrong(i, self.checked);
            let color = if wrong {
                danger
            } else if given {
                ink
            } else {
                own
            };
            let scale = if self.changed.0 == i && !given { table::pop(ui, id.with(("digit", self.changed.1))) } else { 1.0 };
            table::label(ui, r, &d.to_string(), 0.56 * c, if given { Weight::Bold } else { Weight::Medium }, color, scale);
            if wrong {
                // Not only the color tells it.
                let y = r.max.y - 0.13 * c;
                ui.painter().line(vec2(r.min.x + 0.28 * c, y), vec2(r.max.x - 0.28 * c, y), (0.05 * c).max(1.5), danger);
            }
        }
        let (thin, thick) = (paper.lerp(ink, 0.16), paper.lerp(ink, 0.6));
        for (strong, k) in (0..=9).filter(|k| k % 3 != 0).map(|k| (false, k)).chain([(true, 3), (true, 6)]) {
            let (w, color) = if strong { (2.0, thick) } else { (1.0, thin) };
            let d = k as f32 * c;
            let (a, b) = (board.rect.min, board.rect.max);
            ui.painter().fill(rect(a.x + d - 0.5 * w, a.y - 1.0, w, b.y - a.y + 2.0), Corners::Sharp, color);
            ui.painter().fill(rect(a.x - 1.0, a.y + d - 0.5 * w, b.x - a.x + 2.0, w), Corners::Sharp, color);
        }
        ui.painter().stroke(board.rect.expand(1.0), table::ROUND, 2.0, thick);
        if !wait {
            table::mark(ui, board.place(self.cursor % 9, self.cursor / 9));
        }
    }

    /// The digits as keys, for the mouse, with how many of each are missing.
    fn pad(&mut self, ui: &mut Ui, room: Rect, beside: bool) {
        let id = ui.id().with("pad");
        let accent = ui.ctx.theme.accent;
        let (ink, faint) = (ui.surface.text(), ui.surface.secondary());
        let on = !self.is_locked();
        let gap = if beside { 8.0 } else { 4.0 };
        let (columns, size) = if beside {
            (3, vec2((room.width() - 2.0 * gap) / 3.0, ((room.height() - 4.0 * gap - 60.0) / 4.0).clamp(40.0, 74.0)))
        } else {
            let w = ((room.width() - 10.0 * gap) / 11.0).min(60.0);
            (11, vec2(w, room.height()))
        };
        let left = if beside { room.min.x } else { room.center().x - 0.5 * (11.0 * size.x + 10.0 * gap) };
        let place = |k: usize| rect(left + (k % columns) as f32 * (size.x + gap), room.min.y + (k / columns) as f32 * (size.y + gap), size.x, size.y);
        for d in 1..=9u8 {
            let r = place(usize::from(d) - 1);
            let missing = self.now.missing(d);
            if table::button(ui, id.with(d), r, &d.to_string(), on && missing > 0, self.noting).clicked {
                self.enter(d, self.noting);
            }
            let color = if missing > 0 { ink } else { faint.alpha(0.5) };
            if beside {
                table::label(ui, r.translate(vec2(0.0, -5.0)), &d.to_string(), 24.0, Weight::Semibold, color, 1.0);
                table::label(ui, rect(r.min.x, r.max.y - 20.0, r.width(), 16.0), &missing.to_string(), 11.0, Weight::Regular, faint, 1.0);
            } else {
                table::label(ui, r, &d.to_string(), 18.0, Weight::Semibold, color, 1.0);
            }
        }
        // Below the digits, or after them.
        let (notes, clear) = if beside {
            let (half, top) = (0.5 * (room.width() - gap), room.min.y + 3.0 * (size.y + gap));
            (rect(left, top, half, size.y.min(48.0)), rect(left + half + gap, top, half, size.y.min(48.0)))
        } else {
            (place(9), place(10))
        };
        let keys: [(Rect, Icon, &str, &str); 2] = [(notes, icons::PENCIL, tr("Notes"), tr("Space")), (clear, icons::BACKSPACE, tr("Clear"), "Del")];
        for (i, (r, icon, name, key)) in keys.into_iter().enumerate() {
            let chosen = i == 0 && self.noting;
            let hit = table::button(ui, id.with(("key", i)), r, name, on, chosen).tooltip(ui, &format!("{name} ({key})"));
            if hit.clicked {
                if i == 0 {
                    self.noting = !self.noting;
                } else {
                    self.enter(0, false);
                }
            }
            let color = if chosen { accent.lerp(ink, 0.5) } else { ink };
            if beside {
                let l = ui.layout_text(name, &TextStyle::new(ui.ctx.theme.body_size).max_lines(1), Some(r.width() - 44.0));
                let x = r.center().x - 0.5 * (l.size.x + 24.0);
                ui.painter().icon(vec2(x + 8.0, r.center().y), 17.0, icon, color);
                ui.painter().text(vec2(x + 24.0, r.center().y - 0.5 * l.size.y), &l, color);
            } else {
                ui.painter().icon(r.center(), 17.0, icon, color);
            }
        }
        if beside {
            let left = self.now.cells.iter().filter(|&&d| d == 0).count();
            let text = if self.making.is_some() {
                tr("Making a puzzle…").to_string()
            } else if self.won {
                tr("Solved!").to_string()
            } else {
                format!("{left} {}", tr("cells to fill"))
            };
            let l = ui.layout_text(&text, &ui.ctx.theme.body(), Some(room.width()));
            ui.painter().text(vec2(room.min.x + 2.0, notes.max.y + 14.0), &l, faint);
        }
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let args = rt::args();
    if !args.is_empty() {
        std::process::exit(command::run(&args));
    }
    App::new("Sudoku").size(820.0, 580.0).run_program(Sudoku::new());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game() -> Sudoku {
        let mut s = Sudoku::new();
        let (p, full) = generate(7, 40);
        s.making = None;
        s.now = State::new(0, p, full);
        s.cursor = p.iter().position(|&d| d == 0).expect("an empty cell");
        s
    }

    #[test]
    fn a_digit_clears_the_notes_it_rules_out_and_undo_brings_them_back() {
        let mut s = game();
        let i = s.cursor;
        let d = s.now.solution[i];
        let other = (0..81).find(|&j| j != i && sees(i, j) && s.now.cells[j] == 0).expect("another empty cell");
        s.cursor = other;
        s.enter(d, true);
        assert_eq!(s.now.notes[other], 1 << d);
        s.cursor = i;
        s.enter(d, false);
        assert_eq!((s.now.cells[i], s.now.notes[other]), (d, 0));
        s.undo();
        assert_eq!((s.now.cells[i], s.now.notes[other]), (0, 1 << d));
        s.undo();
        assert_eq!(s.now.notes[other], 0);
    }

    #[test]
    fn the_givens_stay() {
        let mut s = game();
        s.cursor = s.now.givens.iter().position(|&d| d != 0).expect("a given");
        let before = s.now.cells;
        s.enter(0, false);
        s.enter(5, false);
        assert_eq!((s.now.cells, s.past.len()), (before, 0));
    }

    #[test]
    fn mistakes_are_told_when_somebody_asks() {
        let mut s = game();
        let i = s.cursor;
        let wrong = (1..=9).find(|&d| {
            let mut g = s.now.cells;
            g[i] = d;
            d != s.now.solution[i] && !is_conflict(&g, i)
        });
        if let Some(d) = wrong {
            s.enter(d, false);
            assert_eq!((s.now.is_wrong(i, false), s.now.is_wrong(i, true)), (false, true));
        }
        s.enter(0, false);
        assert!(!s.now.is_wrong(i, true), "an empty cell is no mistake");
    }
}
