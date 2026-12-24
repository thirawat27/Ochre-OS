//! Mines: open every cell without a mine. A number tells how many mines are around it.

mod field;
#[path = "../../chess/src/table.rs"]
mod table;

use abi::{button, ev, key};
use alovira::prelude::*;
use alovira::{Key, icons};

use field::{Field, State};
use table::{Act, Board, Choice, Plate, Tools, Watch, now};

/// Width, height and mines of the levels.
const LEVELS: [(usize, usize, usize); 3] = [(9, 9, 10), (16, 16, 40), (30, 16, 99)];
const BEST: &str = "/home/.mines";
/// Blue, green, red and so on, as people know them from other mine fields.
const NUMBERS: [u32; 9] = [0, 0x2f6fe0, 0x23874e, 0xd93a40, 0x5340d6, 0xa6521f, 0x0b807d, 0x444444, 0x777777];

fn log(s: &str) {
    rt::log(&format!("mines: {s}"));
}

struct Mines {
    field: Field,
    level: usize,
    watch: Watch,
    best: Vec<Option<u64>>,
    record: bool,
    /// The cell that the keys are on, once they were used.
    cursor: Option<usize>,
    last_cursor: usize,
    /// Where something was opened last. The rest opens from there like a wave.
    from: usize,
    games: u64,
    /// The cell that got a flag last, and how often that happened: for the movement.
    flagged: (usize, u64),
    /// The middle button was pressed. Alovira does not know it.
    middle: bool,
}

impl Mines {
    fn new() -> Self {
        let (w, h, n) = LEVELS[0];
        let best = table::read_best(BEST, LEVELS.len());
        let mut m = Self {
            field: Field::new(w, h, n, 1),
            level: 0,
            watch: Watch::default(),
            best,
            record: false,
            cursor: None,
            last_cursor: 0,
            from: 0,
            games: 0,
            flagged: (0, 0),
            middle: false,
        };
        m.start();
        m
    }

    fn start(&mut self) {
        let (w, h, n) = LEVELS[self.level];
        self.field = Field::new(w, h, n, table::seed());
        self.watch = Watch::default();
        self.last_cursor = h / 2 * w + w / 2;
        self.cursor = self.cursor.map(|_| self.last_cursor);
        self.games += 1;
        self.record = false;
        log(&format!("new {w}x{h} game, {n} mines"));
    }

    fn open(&mut self, i: usize) {
        if self.field.is_over() {
            return;
        }
        self.from = i;
        self.field.click(i);
        match self.field.state {
            State::Ready | State::Playing => {}
            State::Won => {
                self.watch.stop(now());
                let time = self.watch.read(now()) / 1000;
                let best = &mut self.best[self.level];
                self.record = best.is_none_or(|b| time < b);
                if self.record {
                    *best = Some(time);
                    table::write_best(BEST, &self.best);
                }
                log(&format!("cleared in {time} s"));
                alovira::sound::play("done");
            }
            State::Lost(_) => {
                log("game over");
                alovira::sound::play("error");
            }
        }
    }

    fn flag(&mut self, i: usize) {
        self.field.flag(i);
        self.flagged = (i, self.flagged.1 + 1);
    }

    fn act(&mut self, a: Act) {
        if let Act::Choose(_, level) = a {
            self.level = level;
        }
        self.start();
    }

    fn keys(&mut self, ui: &mut Ui) {
        table::leave(ui);
        for k in table::keys(ui) {
            if let Some((dx, dy)) = table::arrow(k) {
                let i = self.cursor.unwrap_or(self.last_cursor);
                let (w, h) = (self.field.width as i32, self.field.height as i32);
                let (x, y) = (i as i32 % w + dx, i as i32 / w + dy);
                // The first press only shows where it is.
                self.last_cursor = if self.cursor.is_none() { i } else { (y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) as usize };
                self.cursor = Some(self.last_cursor);
                continue;
            }
            match (k, self.cursor) {
                (Key::Enter | Key::Space, _) if self.field.is_over() => self.start(),
                (Key::Char('n'), _) => self.start(),
                (Key::Enter | Key::Space, Some(i)) => self.open(i),
                (Key::Char('f'), Some(i)) => self.flag(i),
                (Key::Enter | Key::Space | Key::Char('f'), None) => self.cursor = Some(self.last_cursor),
                _ => {}
            }
        }
    }

    fn figures(&self) -> Vec<(&'static str, String)> {
        let left = self.field.mines as i64 - self.field.flags() as i64;
        let mut all = vec![(tr("Mines left"), left.to_string()), (tr("Time"), table::minutes(self.watch.read(now())))];
        if let Some(b) = self.best[self.level] {
            all.push((tr("Best"), table::minutes(1000 * b)));
        }
        all
    }
}

impl Program for Mines {
    fn header(&mut self, ui: &mut Ui) {
        let levels = [tr("Easy"), tr("Medium"), tr("Hard")];
        let choices = [Choice { name: tr("Level"), options: &levels, chosen: self.level }];
        let tools = Tools { figures: &self.figures(), choices: &choices, ..Tools::default() };
        if let Some(a) = tools.show(ui) {
            self.act(a);
        }
    }

    fn system_event(&mut self, _ctx: &mut Context, e: &abi::Event) -> bool {
        match e.kind {
            ev::KEY_DOWN if e.code == key::f(2) => self.start(),
            ev::MOUSE_DOWN if e.code == button::MIDDLE => self.middle = true,
            _ => return false,
        }
        true
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.keys(ui);
        if ui.ctx.input.focused && self.field.state == State::Playing {
            self.watch.run(now());
        } else {
            self.watch.stop(now());
        }
        self.watch.tick(ui, now());
        let room = table::room(ui, &self.figures());
        let board = Board::fit(room, self.field.width, self.field.height);
        self.board(ui, &board);
        let time = table::minutes(self.watch.read(now()));
        let mut text = format!("{}: {time}", tr("Your time"));
        let (icon, title) = match self.field.state {
            State::Won => (icons::TROPHY, tr("You win!")),
            State::Lost(_) => {
                text = tr("That was a mine.").into();
                (icons::BOMB, tr("Game over"))
            }
            _ => return,
        };
        if self.record {
            text = format!("{text} · {}", tr("a new best"));
        }
        // It keeps away from what happened last.
        let low = self.from / self.field.width * 2 > self.field.height;
        let above = rect(room.min.x, room.min.y, room.width(), 0.42 * room.height());
        if (Plate { icon, title, text: &text, button: tr("New game") }).show(ui, if low { above } else { room }) {
            self.start();
        }
    }
}

impl Mines {
    fn board(&mut self, ui: &mut Ui, board: &Board) {
        board.tray(ui);
        let id = ui.id().with("board");
        let hit = ui.interact(id, board.rect, Sense::Click);
        let over = hit.pointer.filter(|_| hit.hovered || hit.held).and_then(|p| board.square(p)).map(|(x, y)| y * self.field.width + x);
        if hit.pressed || hit.secondary_clicked {
            self.cursor = None;
        }
        if let Some(i) = over {
            if hit.clicked {
                self.open(i);
            } else if hit.secondary_clicked {
                self.flag(i);
            } else if self.middle && self.field.cells[i].open {
                self.open(i);
            }
            self.last_cursor = i;
        }
        self.middle = false;
        let theme = &ui.ctx.theme;
        let (paper, accent, danger, dark) = (table::paper(theme), theme.accent, theme.danger, theme.dark);
        let (ground, bomb) = (ui.surface.fill(), ui.surface.text());
        let closed = if dark { accent.lerp(Color::hex(0x2b2b31), 0.45) } else { accent.lerp(Color::WHITE, 0.22) };
        let ink = closed.contrasting();
        let c = board.cell;
        let gap = if c > 24.0 { 1.5 } else { 1.0 };
        let corners = Corners::Round((0.18 * c).min(9.0));
        let over_all = self.field.is_over();
        let origin = vec2((self.from % self.field.width) as f32, (self.from / self.field.width) as f32);
        for i in 0..self.field.cells.len() {
            let cell = self.field.cells[i];
            let (x, y) = (i % self.field.width, i / self.field.width);
            let r = board.place(x, y).shrink(gap);
            let lost = matches!(self.field.state, State::Lost(_));
            let shown = cell.open || (lost && cell.mine && !cell.flag);
            // 0 while it is closed, 1 when it is open.
            let t = if shown {
                let wait = (origin.distance(vec2(x as f32, y as f32)) * if cell.mine { 0.035 } else { 0.018 }).min(0.6);
                ui.ctx.play(id.with((self.games, i)), &Track::new(0.0).wait(wait).to(1.0, 0.12, Easing::OUT))
            } else {
                0.0
            };
            if t > 0.0 {
                let boom = self.field.state == State::Lost(i);
                ui.painter().fill(r, corners, if boom { danger } else { ground });
                if !boom {
                    ui.painter().fill(r, corners, paper.alpha(0.75));
                }
                if cell.mine {
                    ui.painter().icon(r.center(), 0.72 * c, icons::BOMB_SOLID, if boom { Color::WHITE } else { bomb });
                } else {
                    let n = self.field.count(i);
                    if n > 0 {
                        let color = Color::hex(NUMBERS[n]);
                        let color = if dark { color.lerp(Color::WHITE, 0.45) } else { color };
                        table::label(ui, r, &n.to_string(), 0.58 * c, Weight::Bold, color, 0.7 + 0.3 * t);
                    }
                }
            }
            if t < 1.0 {
                let lit = over == Some(i) && !over_all && !shown;
                let color = if lit { closed.lerp(Color::WHITE, if hit.held { 0.35 } else { 0.2 }) } else { closed };
                ui.faded(1.0 - t, |ui| {
                    ui.painter().fill(r, corners, Paint::vertical(color.lerp(Color::WHITE, 0.1), color));
                    if cell.flag {
                        let up = if self.flagged.0 == i { table::pop(ui, id.with(("flag", self.flagged.1))) } else { 1.0 };
                        ui.painter().icon(r.center(), 0.62 * c * up, icons::FLAG_SOLID, ink);
                        if lost && !cell.mine {
                            // There was no mine.
                            let d = 0.26 * c;
                            ui.painter().line(r.center() - vec2(d, d), r.center() + vec2(d, d), (0.09 * c).max(2.0), danger);
                        }
                    }
                });
            }
        }
        if let Some(i) = self.cursor {
            table::mark(ui, board.place(i % self.field.width, i / self.field.width));
        }
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    App::new("Mines").size(640.0, 640.0).run_program(Mines::new());
}
