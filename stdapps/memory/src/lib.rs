//! Memory: find the pairs among cards that lie face down.

mod cards;
#[path = "../../chess/src/table.rs"]
mod table;

use std::time::Duration;

use alovira::prelude::*;
use alovira::{Key, icons};

use cards::{Game, SIZES};
use table::{Act, Board, Choice, Plate, Tools, now};

/// Two cards that do not match stay up this long.
const SHOWN: u64 = 900;
/// Twelve pictures that differ in shape and color.
const FACES: [Icon; 12] = [
    icons::HEART,
    icons::STAR,
    icons::DROP,
    icons::CROWN,
    icons::KEY,
    icons::FLAG_SOLID,
    icons::COFFEE,
    icons::CUBE,
    icons::BOMB_SOLID,
    icons::LIGHT_BULB,
    icons::TROPHY,
    icons::PALETTE,
];

pub fn log(s: &str) {
    rt::log(&format!("memory: {s}"));
}

struct Memory {
    game: Game,
    games: u64,
    /// When the two cards go down.
    down: u64,
    cursor: Option<usize>,
}

impl Memory {
    fn start(&mut self, size: usize) {
        self.game = Game::new(size, table::seed());
        self.games += 1;
        self.cursor = self.cursor.map(|_| 0);
        log(&format!("new {}x{} game", SIZES[size].0, SIZES[size].1));
    }

    fn turn(&mut self, i: usize) {
        if self.game.is_over() || !self.game.turn(i) {
            return;
        }
        self.down = now() + SHOWN;
        if self.game.is_over() {
            log(&format!("all pairs found in {} turns", self.game.turns));
            alovira::sound::play("done");
        }
    }

    fn keys(&mut self, ui: &mut Ui) {
        table::leave(ui);
        let (w, h) = (SIZES[self.game.size].0 as i32, SIZES[self.game.size].1 as i32);
        for k in table::keys(ui) {
            match (k, self.cursor) {
                (Key::Enter | Key::Space, _) if self.game.is_over() => self.start(self.game.size),
                (Key::Char('n'), _) => self.start(self.game.size),
                (Key::Enter | Key::Space, Some(i)) => self.turn(i),
                (Key::Enter | Key::Space, None) => self.cursor = Some(0),
                (k, at) => {
                    if let Some((dx, dy)) = table::arrow(k) {
                        let i = at.unwrap_or(0) as i32;
                        self.cursor = Some(if at.is_none() { 0 } else { ((i / w + dy).clamp(0, h - 1) * w + (i % w + dx).clamp(0, w - 1)) as usize });
                    }
                }
            }
        }
    }

    fn figures(&self) -> [(&'static str, String); 2] {
        [(tr("Pairs"), format!("{}/{}", self.game.pairs(), self.game.cards.len() / 2)), (tr("Turns"), self.game.turns.to_string())]
    }
}

impl Program for Memory {
    fn header(&mut self, ui: &mut Ui) {
        let choices = [Choice { name: tr("Size"), options: &["4 × 3", "4 × 4", "6 × 4"], chosen: self.game.size }];
        match (Tools { figures: &self.figures(), choices: &choices, ..Tools::default() }).show(ui) {
            Some(Act::Choose(_, size)) => self.start(size),
            Some(_) => self.start(self.game.size),
            None => {}
        }
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.keys(ui);
        if self.game.up.len() == 2 {
            let wait = self.down.saturating_sub(now());
            if wait == 0 {
                self.game.up.clear();
            } else {
                ui.ctx.request_repaint_after(Duration::from_millis(wait));
            }
        }
        let room = table::room(ui, &self.figures());
        let (w, h) = SIZES[self.game.size];
        let board = Board::fit(room, w, h);
        board.tray(ui);
        let id = ui.id().with(self.games);
        let hues = table::hues::<6>(&ui.ctx.theme);
        let (paper, accent, success) = (table::paper(&ui.ctx.theme), ui.ctx.theme.accent, ui.ctx.theme.success);
        let back = if ui.ctx.theme.dark { accent.lerp(Color::hex(0x2b2b31), 0.45) } else { accent.lerp(Color::WHITE, 0.22) };
        for i in 0..self.game.cards.len() {
            let r = board.place(i % w, i / w).shrink(0.04 * board.cell);
            let hit = ui.interact(id.with(("card", i)), r, Sense::Press);
            if hit.pressed {
                self.cursor = None;
                self.turn(i);
            }
            let (found, up) = (self.game.found[i], self.game.up.contains(&i));
            let t = table::ease(ui, id.with(("up", i)), if found || up { 1.0 } else { 0.0 }, Motion::SMOOTH);
            // Narrow in the middle of the way, where the other side comes up.
            let wide = (1.0 - 2.0 * t).abs().clamp(0.03, 1.0);
            let r = Rect::from_center_size(r.center(), vec2(r.width() * wide, r.height()));
            let corners = Corners::Round((0.12 * board.cell).min(0.5 * r.width()));
            if t < 0.5 {
                let color = if hit.hovered { back.lerp(Color::WHITE, 0.18) } else { back };
                ui.painter().fill(r, corners, Paint::vertical(color.lerp(Color::WHITE, 0.12), color));
                continue;
            }
            let k = self.game.cards[i];
            ui.painter().fill(r, corners, paper);
            if found {
                ui.painter().stroke(r, corners, 2.0, success);
            }
            if wide > 0.4 {
                ui.painter().icon(r.center(), 0.56 * board.cell * wide, FACES[k], hues[k % 6]);
            }
        }
        if let Some(i) = self.cursor {
            table::mark(ui, board.place(i % w, i / w));
        }
        if self.game.is_over() {
            let text = format!("{}: {}", tr("Turns"), self.game.turns);
            if (Plate { icon: icons::TROPHY, title: tr("You win!"), text: &text, button: tr("New game") }).show(ui, room) {
                self.start(self.game.size);
            }
        }
    }
}

pub fn main() {
    let args = rt::args();
    if !args.is_empty() {
        std::process::exit(cards::run(&args));
    }
    log("ready");
    let game = Game::new(1, table::seed());
    // The key of the title has the memory of the computer in Thai, so the game has its own.
    App::new(if alovira::is_thai() { "จับคู่ภาพ" } else { "Memory" }).size(640.0, 640.0).run_program(Memory { game, games: 0, down: 0, cursor: None });
}
