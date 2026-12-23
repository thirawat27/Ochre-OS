//! Falling Blocks: fill rows to make them go away.

mod game;
#[path = "../../chess/src/table.rs"]
mod table;

use std::time::Duration;

use alovira::Key;
use alovira::icons;
use alovira::prelude::*;

use game::{Game, H, Piece, SHAPES, W};
use table::{Act, Board, Plate, Tool, Tools, now};

pub fn log(s: &str) {
    rt::log(&format!("blocks: {s}"));
}

struct Blocks {
    game: Game,
    paused: bool,
    next: u64,
    /// The column of the pointer, to follow it only when it moves to another one.
    column: Option<usize>,
}

impl Blocks {
    fn start(&mut self) {
        self.game = Game::new(table::seed());
        self.paused = false;
        self.next = now() + self.game.interval();
        log("new game");
    }

    fn toggle(&mut self) {
        if self.game.over {
            return self.start();
        }
        self.paused = !self.paused;
        self.next = now() + self.game.interval();
    }

    fn drop_now(&mut self) {
        self.game.drop_now();
        self.next = now() + self.game.interval();
    }

    fn keys(&mut self, ui: &mut Ui) {
        table::leave(ui);
        for k in table::keys(ui) {
            match k {
                Key::Char('p') => self.toggle(),
                // Not in the middle of a game, where it would be a slip.
                Key::Char('n') if self.game.over || self.paused => self.start(),
                Key::Enter if self.game.over || self.paused => self.toggle(),
                _ if self.game.over || self.paused => {}
                Key::Left | Key::Char('a') => _ = self.game.shift(-1),
                Key::Right | Key::Char('d') => _ = self.game.shift(1),
                Key::Up | Key::Char('x' | 'w') => self.game.turn(),
                Key::Down | Key::Char('s') => {
                    self.game.fall();
                    self.game.score += 1;
                    self.next = now() + self.game.interval();
                }
                Key::Space => self.drop_now(),
                Key::Char('c') => self.game.hold(),
                _ => {}
            }
        }
    }

    fn fall(&mut self, ui: &mut Ui) {
        if !ui.ctx.input.focused && !self.game.over {
            self.paused = true;
        }
        if self.paused || self.game.over {
            return;
        }
        let time = now();
        if time >= self.next {
            self.game.fall();
            self.next = time + self.game.interval();
        }
        if !self.game.over {
            ui.ctx.request_repaint_after(Duration::from_millis(self.next.saturating_sub(time)));
        }
    }

    fn figures(&self) -> [(&'static str, String); 3] {
        [(tr("Score"), self.game.score.to_string()), (tr("Rows"), self.game.lines.to_string()), (tr("Level"), self.game.level().to_string())]
    }
}

fn block(ui: &mut Ui, r: Rect, color: Color) {
    let r = r.shrink(if r.width() > 16.0 { 1.0 } else { 0.5 });
    let corners = Corners::Round(0.18 * r.width());
    ui.painter().fill(r, corners, Paint::vertical(color.lerp(Color::WHITE, 0.18), color));
}

impl Program for Blocks {
    fn header(&mut self, ui: &mut Ui) {
        let (icon, name) = if self.paused { (Icon::Play, tr("Resume")) } else { (Icon::Pause, tr("Pause")) };
        let more = [Tool { icon, name, keys: "P", on: !self.game.over }];
        match (Tools { figures: &self.figures(), more: &more, ..Tools::default() }).show(ui) {
            Some(Act::New) => self.start(),
            Some(_) => self.toggle(),
            None => {}
        }
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.keys(ui);
        self.fall(ui);
        let room = table::room(ui, &self.figures());
        // The next piece and the one on hold stand beside the well, both together in the middle.
        let cell = (room.height() / H as f32).min(room.width() / (W as f32 + 5.4)).floor();
        let side = 5.0 * cell;
        let left = room.center().x - 0.5 * (W as f32 * cell + side + 20.0);
        let board = Board::fit(rect(left, room.min.y, W as f32 * cell, room.height()), W, H);
        self.board(ui, &board);
        for (i, (name, kind)) in [(tr("Next"), self.game.next.first().copied()), (tr("Hold (C)"), self.game.hold)].into_iter().enumerate() {
            let r = rect(board.rect.max.x + 20.0, board.rect.min.y + i as f32 * (4.0 * cell + 34.0), side, 3.6 * cell);
            let (paper, edge, faint) = (table::paper(&ui.ctx.theme), ui.surface.separator(), ui.surface.secondary());
            let l = ui.layout_text(name, &ui.ctx.theme.caption().max_lines(1), Some(side));
            ui.painter().text(vec2(r.min.x + 2.0, r.min.y), &l, faint);
            let r = r.translate(vec2(0.0, 20.0));
            if i == 1 && ui.interact(ui.id().with("hold"), r, Sense::Click).clicked && !self.paused && !self.game.over {
                self.game.hold();
            }
            ui.painter().fill(r, Corners::Smooth(12.0), paper);
            ui.painter().stroke(r, Corners::Smooth(12.0), 1.0, edge);
            if let Some(k) = kind {
                let shape = SHAPES[k].map(|(x, y)| vec2(x as f32, y as f32));
                let most = shape.iter().fold(Vec2::ZERO, |m, p| vec2(m.x.max(p.x), m.y.max(p.y)));
                let least = shape.iter().fold(vec2(9.0, 9.0), |m, p| vec2(m.x.min(p.x), m.y.min(p.y)));
                let c = 0.9 * cell;
                let from = r.center() - (most + least + Vec2::splat(1.0)) * (0.5 * c);
                let color = table::hues::<7>(&ui.ctx.theme)[k];
                shape.iter().for_each(|p| block(ui, Rect::from_min_size(from + *p * c, Vec2::splat(c)), color));
            }
        }
        let score = format!("{}: {}", tr("Score"), self.game.score);
        let plate = if self.game.over {
            Plate { icon: icons::TROPHY, title: tr("Game over"), text: &score, button: tr("New game") }
        } else if self.paused {
            Plate { icon: Icon::Pause, title: tr("Paused"), text: tr("Arrows move and turn · Space drops"), button: tr("Resume") }
        } else {
            return;
        };
        // In the middle of the well, where there is room for that.
        let half = board.rect.center().x - room.min.x;
        let below = if half >= 210.0 { rect(room.min.x, room.min.y, 2.0 * half, room.height()) } else { room };
        if plate.show(ui, below) {
            self.toggle();
        }
    }
}

impl Blocks {
    fn board(&mut self, ui: &mut Ui, board: &Board) {
        board.tray(ui);
        // The piece follows the pointer, a click turns it, and the other button drops it.
        let hit = ui.interact(ui.id().with("board"), board.rect, Sense::Press);
        let column = hit.pointer.filter(|_| hit.hovered).and_then(|p| board.square(p)).map(|s| s.0);
        if !self.paused && !self.game.over {
            if let Some(c) = column.filter(|_| column != self.column) {
                for _ in 0..W {
                    let middle = self.game.cur.cells().iter().map(|c| c.0).sum::<i32>() as f32 / 4.0;
                    let d = c as f32 - middle;
                    if d.abs() < 0.75 || !self.game.shift(if d > 0.0 { 1 } else { -1 }) {
                        break;
                    }
                }
            }
            if hit.secondary_clicked {
                self.drop_now();
            } else if hit.pressed {
                self.game.turn();
            }
        }
        self.column = column;
        let colors = table::hues::<7>(&ui.ctx.theme);
        let (paper, ink) = (table::paper(&ui.ctx.theme), ui.surface.text());
        ui.painter().fill(board.rect, Corners::Round(6.0), paper);
        for x in 1..W {
            let r = board.place(x, 0);
            ui.painter().fill(rect(r.min.x, r.min.y, 1.0, board.rect.height()), Corners::Sharp, ink.alpha(0.05));
        }
        for (y, row) in self.game.well.iter().enumerate() {
            for (x, &v) in row.iter().enumerate().filter(|c| *c.1 != 0) {
                block(ui, board.place(x, y), colors[usize::from(v) - 1]);
            }
        }
        if self.game.over {
            return;
        }
        let color = colors[self.game.cur.kind];
        let shown = |p: Piece| p.cells().into_iter().filter(|c| c.1 >= 0).map(|(x, y)| board.place(x as usize, y as usize));
        for r in shown(self.game.landing()) {
            let r = r.shrink(1.5);
            ui.painter().fill(r, Corners::Round(0.18 * r.width()), color.alpha(0.16));
            ui.painter().stroke(r, Corners::Round(0.18 * r.width()), 1.5, color.alpha(0.6));
        }
        for r in shown(self.game.cur) {
            block(ui, r, color);
        }
    }
}

pub fn main() {
    let args = rt::args();
    if !args.is_empty() {
        std::process::exit(game::run(&args));
    }
    let game = Game::new(table::seed());
    let next = now() + game.interval();
    log("ready");
    App::new("Falling Blocks").size(640.0, 680.0).run_program(Blocks { game, paused: false, next, column: None });
}
