//! 2048: slide the tiles, equal ones become one.

mod game;
#[path = "../../chess/src/table.rs"]
mod table;

use alovira::prelude::*;
use alovira::{Key, icons};

use game::{Dir, Game, N, can_move};
use table::{Act, Board, Plate, Tools};

pub fn log(s: &str) {
    rt::log(&format!("merge: {s}"));
}

struct Merge {
    game: Game,
    told: bool,
}

impl Merge {
    fn play(&mut self, d: Dir, ui: &mut Ui) {
        self.game.play(d);
        if self.game.won_shown && !self.told {
            self.told = true;
            ui.toast(tr("You made 2048. The game goes on."));
            alovira::sound::play("done");
        }
    }

    fn start(&mut self) {
        // A new game by mistake can be undone.
        let old = (self.game.board, self.game.score);
        self.game.restart();
        self.game.undo = Some(old);
        self.told = false;
    }

    fn undo(&mut self) {
        if let Some((board, score)) = self.game.undo.take() {
            (self.game.board, self.game.score) = (board, score);
            self.game.moves.clear();
            self.game.born = None;
            self.game.step += 1;
        }
    }

    fn figures(&self) -> [(&'static str, String); 2] {
        [(tr("Score"), self.game.score.to_string()), (tr("Best"), self.game.best.to_string())]
    }

    fn tile(ui: &mut Ui, r: Rect, value: u32, scale: f32) {
        // From the paper over the accent color to its dark side.
        let (accent, paper) = (ui.ctx.theme.accent, table::paper(&ui.ctx.theme));
        let step = value.max(2).ilog2() as f32;
        let color = if step <= 7.0 { paper.lerp(accent, 0.16 + (step - 1.0) * 0.13) } else { accent.lerp(Color::BLACK, ((step - 7.0) * 0.1).min(0.6)) };
        let r = Rect::from_center_size(r.center(), r.size() * scale);
        ui.painter().fill(r, Corners::Round(0.1 * r.width()), color);
        let text = value.to_string();
        let size = r.width() * [0.46, 0.46, 0.46, 0.38, 0.3, 0.25, 0.21][text.len().min(6)];
        table::label(ui, r, &text, size, Weight::Bold, color.contrasting(), 1.0);
    }
}

impl Program for Merge {
    fn header(&mut self, ui: &mut Ui) {
        match (Tools { figures: &self.figures(), undo: Some(self.game.undo.is_some()), ..Tools::default() }).show(ui) {
            Some(Act::Undo) => self.undo(),
            Some(_) => self.start(),
            None => {}
        }
    }

    fn ui(&mut self, ui: &mut Ui) {
        if ui.ctx.has_keyboard() && ui.ctx.input.take_shortcut('z') {
            self.undo();
        }
        table::leave(ui);
        let over = !can_move(&self.game.board);
        let dir = |(x, y): (i32, i32)| match (x, y) {
            (-1, _) => Dir::Left,
            (1, _) => Dir::Right,
            (_, -1) => Dir::Up,
            _ => Dir::Down,
        };
        for k in table::keys(ui) {
            match k {
                Key::Char('n') => self.start(),
                Key::Enter if over => self.start(),
                k => {
                    if let Some(way) = table::arrow(k) {
                        self.play(dir(way), ui);
                    }
                }
            }
        }
        let room = table::room(ui, &self.figures());
        let board = Board::fit(room, N, N);
        board.tray(ui);
        let hit = ui.interact(ui.id().with("board"), board.rect, Sense::Drag);
        if let Some(p) = hit.pointer.filter(|_| hit.released) {
            // The mouse pushes the tiles.
            let d = p - ui.ctx.input.press_origin;
            if d.x.abs().max(d.y.abs()) > 24.0 {
                self.play(dir(if d.x.abs() > d.y.abs() { (d.x.signum() as i32, 0) } else { (0, d.y.signum() as i32) }), ui);
            }
        }
        let gap = 0.045 * board.cell;
        // Empty places lie deeper than the tiles, in both themes.
        let empty = Color::BLACK.alpha(if ui.ctx.theme.dark { 0.28 } else { 0.07 });
        for i in 0..N * N {
            ui.painter().fill(board.place(i % N, i / N).shrink(gap), Corners::Round(0.09 * board.cell), empty);
        }
        let id = ui.id().with(("step", self.game.step));
        let t = ui.ctx.play(id, &Track::new(0.0).to(1.0, 0.11, Easing::OUT));
        let pop = ui.ctx.play(id.with("pop"), &Track::new(0.0).wait(0.09).to(1.0, 0.12, Easing::OUT));
        if t < 1.0 && !self.game.moves.is_empty() {
            for &(r, c, to_r, to_c, v) in &self.game.moves {
                let at = |a: usize, b: usize| a as f32 + (b as f32 - a as f32) * t;
                Self::tile(ui, board.at(at(c, to_c), at(r, to_r)).shrink(gap), v, 1.0);
            }
        } else {
            for i in 0..N * N {
                let (r, c) = (i / N, i % N);
                let v = self.game.board[r][c];
                if v == 0 {
                    continue;
                }
                let merged = self.game.moves.iter().filter(|m| (m.2, m.3) == (r, c)).count() == 2;
                let scale = if self.game.born == Some((r, c)) {
                    0.3 + 0.7 * pop
                } else if merged {
                    1.0 + 0.1 * (1.0 - pop)
                } else {
                    1.0
                };
                Self::tile(ui, board.place(c, r).shrink(gap), v, scale);
            }
        }
        if over {
            let text = format!("{}: {}", tr("Score"), self.game.score);
            if (Plate { icon: icons::TROPHY, title: tr("Game over"), text: &text, button: tr("New game") }).show(ui, room) {
                self.start();
            }
        }
    }
}

pub fn main() {
    let args = rt::args();
    if !args.is_empty() {
        std::process::exit(game::run(&args));
    }
    log("ready");
    App::new("2048").size(620.0, 620.0).run_program(Merge { game: Game::new(table::seed()), told: false });
}
