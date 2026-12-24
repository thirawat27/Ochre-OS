//! Snake: eat, grow, and run into nothing. The arrow keys or the mouse steer.

mod game;
#[path = "../../chess/src/table.rs"]
mod table;

use std::time::Duration;

use alovira::prelude::*;
use alovira::{Key, icons};

use game::{Game, HEIGHT, Place, Step, WIDTH};
use table::{Board, Plate, Tool, Tools, now};

/// Older versions kept the best score here too.
const BEST: &str = "/home/.snake_best";

fn log(s: &str) {
    rt::log(&format!("snake: {s}"));
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// It waits for the first turn.
    Ready,
    Running,
    Paused,
    Over,
}

struct Snake {
    game: Game,
    mode: Mode,
    best: Vec<Option<u64>>,
    record: bool,
    /// When the last step was, and when the next one is.
    last: u64,
    next: u64,
}

impl Snake {
    fn new() -> Self {
        let mut s = Self { game: Game::new(1), mode: Mode::Ready, best: table::read_best(BEST, 1), record: false, last: 0, next: 0 };
        s.start();
        s
    }

    fn start(&mut self) {
        self.game = Game::new(table::seed());
        (self.mode, self.record) = (Mode::Ready, false);
        log("new game");
    }

    fn run(&mut self) {
        self.mode = Mode::Running;
        self.last = now();
        self.next = self.last + self.game.pace;
    }

    fn turn(&mut self, d: (i32, i32)) {
        match self.mode {
            Mode::Ready | Mode::Paused => {
                self.game.turn(d);
                self.run();
            }
            Mode::Running => self.game.turn(d),
            Mode::Over => {}
        }
    }

    /// Pause and on again, or the next game.
    fn toggle(&mut self) {
        match self.mode {
            Mode::Running => self.mode = Mode::Paused,
            Mode::Ready | Mode::Paused => self.run(),
            Mode::Over => self.start(),
        }
    }

    fn step(&mut self, ui: &mut Ui) {
        if self.mode != Mode::Running {
            return;
        }
        if !ui.ctx.input.focused {
            self.mode = Mode::Paused;
            return;
        }
        let time = now();
        if time >= self.next {
            match self.game.step() {
                Step::Moved => {}
                Step::Ate => beep(880, 40),
                Step::Died | Step::Full => {
                    beep(110, 250);
                    self.finish();
                    return;
                }
            }
            // A computer that was busy does not have to catch up.
            self.last = if time - self.next > self.game.pace { time } else { self.next };
            self.next = self.last + self.game.pace;
        }
        if ui.ctx.theme.reduce_motion {
            ui.ctx.request_repaint_after(Duration::from_millis(self.next.saturating_sub(time)));
        } else {
            ui.ctx.request_repaint();
        }
    }

    fn finish(&mut self) {
        self.mode = Mode::Over;
        let score = self.game.score;
        self.record = score > self.best[0].unwrap_or(0);
        if self.record {
            self.best[0] = Some(score);
            table::write_best(BEST, &self.best);
        }
        log(&format!("game over: score {score}"));
    }

    fn keys(&mut self, ui: &mut Ui) {
        table::leave(ui);
        for k in table::keys(ui) {
            match k {
                Key::Char('p') | Key::Space => self.toggle(),
                // Not in the middle of a game, where it would be a slip.
                Key::Char('n') | Key::Enter if self.mode != Mode::Running => self.start(),
                k => {
                    if let Some(d) = table::arrow(k) {
                        self.turn(d);
                    }
                }
            }
        }
    }

    fn figures(&self) -> [(&'static str, String); 2] {
        [(tr("Score"), self.game.score.to_string()), (tr("Best"), self.best[0].unwrap_or(0).to_string())]
    }
}

/// A short tone. It has its own thread, or the snake would wait for it.
fn beep(tone: usize, ms: usize) {
    std::thread::spawn(move || {
        const RATE: usize = 22050;
        // Without a sound card there is no sound.
        let Ok(s) = rt::audio::Stream::open(RATE as u32, 1) else { return };
        let (n, half) = (RATE * ms / 1000, RATE / tone / 2);
        let wave: Vec<i16> = (0..n).map(|i| ((n - i) * 6000 / n) as i16 * if (i / half).is_multiple_of(2) { 1 } else { -1 }).collect();
        _ = s.write_all(&wave);
    });
}

impl Program for Snake {
    fn header(&mut self, ui: &mut Ui) {
        let (icon, name) = if self.mode == Mode::Running { (Icon::Pause, tr("Pause")) } else { (Icon::Play, tr("Play")) };
        let more = [Tool { icon, name, keys: "P", on: self.mode != Mode::Over }];
        match (Tools { figures: &self.figures(), more: &more, ..Tools::default() }).show(ui) {
            Some(table::Act::New) => self.start(),
            Some(_) => self.toggle(),
            None => {}
        }
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.keys(ui);
        self.step(ui);
        let room = table::room(ui, &self.figures());
        let board = Board::fit(room, WIDTH as usize, HEIGHT as usize);
        self.board(ui, &board);
        let mut text = format!("{}: {}", tr("Score"), self.game.score);
        if self.record {
            text = format!("{text} · {}", tr("a new best"));
        }
        let plate = match self.mode {
            Mode::Running => return,
            Mode::Ready => Plate { icon: Icon::Play, title: tr("Ready?"), text: tr("An arrow key starts, or a click on the field."), button: tr("Play") },
            Mode::Paused => Plate { icon: Icon::Pause, title: tr("Paused"), text: tr("Space or an arrow key goes on."), button: tr("Resume") },
            Mode::Over => Plate { icon: icons::TROPHY, title: tr("Game over"), text: &text, button: tr("New game") },
        };
        if plate.show(ui, room) {
            self.toggle();
        }
    }
}

impl Snake {
    fn board(&mut self, ui: &mut Ui, board: &Board) {
        board.tray(ui);
        let hit = ui.interact(ui.id().with("board"), board.rect, Sense::Press);
        let c = board.cell;
        let center = |p: Place| board.place(0, 0).center() + vec2(p.0 as f32, p.1 as f32) * c;
        if let Some(p) = hit.pointer.filter(|_| hit.pressed) {
            // It turns to the side where the pointer is.
            let (d, way) = (p - center(self.game.body[0]), self.game.heading());
            let turn = if way.0 != 0 { (0, if d.y < 0.0 { -1 } else { 1 }) } else { (if d.x < 0.0 { -1 } else { 1 }, 0) };
            self.turn(turn);
        }
        let theme = &ui.ctx.theme;
        let (paper, ink, success, danger) = (table::paper(theme), ui.surface.text(), theme.success, theme.danger);
        ui.painter().fill(board.rect, table::ROUND, paper);
        for i in (0..WIDTH * HEIGHT).filter(|i| (i % WIDTH + i / WIDTH) % 2 == 0) {
            ui.painter().inside(board.outline()).fill(board.place((i % WIDTH) as usize, (i / WIDTH) as usize), Corners::Sharp, ink.alpha(0.025));
        }
        // How far the current step is.
        let t = if self.mode == Mode::Over || ui.ctx.theme.reduce_motion {
            1.0
        } else if self.mode == Mode::Running {
            (now().saturating_sub(self.last) as f32 / self.game.pace as f32).min(1.0)
        } else {
            1.0
        };
        let food = center(self.game.food);
        table::dot(&mut ui.painter(), food, 0.74 * c, danger);
        table::dot(&mut ui.painter(), food - Vec2::splat(0.13 * c), 0.18 * c, Color::WHITE.alpha(0.6));
        // The points from the head to the tail. Only the ends move, what lies between stays.
        let body: Vec<Vec2> = self.game.body.iter().map(|&p| center(p)).collect();
        let n = body.len();
        let far = if ui.ctx.theme.dark { success.lerp(Color::BLACK, 0.35) } else { success.lerp(Color::BLACK, 0.2) };
        let near = success.lerp(Color::WHITE, 0.12);
        let part = |a: Vec2, b: Vec2, i: usize| {
            let w = c * (0.8 - 0.28 * (i as f32 / n as f32).powi(3));
            let r = Rect::from_min_max(vec2(a.x.min(b.x), a.y.min(b.y)), vec2(a.x.max(b.x), a.y.max(b.y))).expand(0.5 * w);
            (r, Corners::Round(0.5 * w), near.lerp(far, i as f32 / n as f32))
        };
        let head = body[1].lerp(body[0], t);
        let mut p = ui.painter();
        let (r, corners, color) = part(center(self.game.left).lerp(body[n - 1], t), body[n - 1], n - 1);
        p.fill(r, corners, color);
        for i in (1..n - 1).rev() {
            let (r, corners, color) = part(body[i], body[i + 1], i);
            p.fill(r, corners, color);
        }
        let (r, corners, color) = part(head, body[1], 0);
        p.fill(r, corners, color);
        let way = vec2((body[0] - body[1]).x, (body[0] - body[1]).y) / c;
        let side = vec2(-way.y, way.x);
        for s in [-1.0, 1.0] {
            let eye = head + way * (0.1 * c) + side * (0.19 * c * s);
            table::dot(&mut p, eye, 0.26 * c, Color::WHITE);
            table::dot(&mut p, eye + way * (0.05 * c), 0.13 * c, Color::hex(0x1d1d1d));
        }
    }
}

pub fn main() {
    App::new("Snake").size(760.0, 588.0).run_program(Snake::new());
}
