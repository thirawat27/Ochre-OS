//! Reversi: discs between two of the other color change sides. Against the computer or a friend.

mod rules;
#[path = "../../chess/src/table.rs"]
mod table;

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use alovira::prelude::*;
use alovira::{Key, icons, waker};

use rules::{BLACK, Discs, EMPTY, WHITE, best_move, other};
use table::{Act, Board, Choice, Plate, Tools, now};

/// The computer waits this long, so that its move can be followed.
const PACE: u64 = 350;

pub fn log(s: &str) {
    rt::log(&format!("reversi: {s}"));
}

struct Reversi {
    discs: Discs,
    turn: u8,
    over: bool,
    past: Vec<(Discs, u8)>,
    /// Three levels of the computer, and two players.
    mode: usize,
    last: Option<usize>,
    /// The board before the last move, and the number of that move: for the movement.
    before: Discs,
    step: u64,
    cursor: Option<usize>,
    due: u64,
    question: u64,
    thinking: bool,
    answers: (Sender<(u64, Option<usize>)>, Receiver<(u64, Option<usize>)>),
}

impl Reversi {
    fn new() -> Self {
        let b = Discs::start();
        Self {
            discs: b,
            turn: BLACK,
            over: false,
            past: Vec::new(),
            mode: 1,
            last: None,
            before: b,
            step: 0,
            cursor: None,
            due: 0,
            question: 0,
            thinking: false,
            answers: channel(),
        }
    }

    fn start(&mut self) {
        let old = (self.discs, self.turn);
        let begun = !self.past.is_empty() && !self.over;
        // The number of steps goes on, or the movement of the last game would be shown.
        *self = Self {
            mode: self.mode,
            cursor: self.cursor,
            step: self.step + 1,
            question: self.question + 1,
            answers: std::mem::replace(&mut self.answers, channel()),
            ..Self::new()
        };
        if begun {
            // A new game by mistake can be undone.
            self.past.push(old);
        }
        log("new game");
    }

    fn is_computers_turn(&self) -> bool {
        self.mode < 3 && self.turn == WHITE && !self.over
    }

    fn play(&mut self, i: usize) {
        let before = (self.discs, self.turn);
        if self.over || !self.discs.play(i, self.turn) {
            return;
        }
        self.past.push(before);
        self.before = before.0;
        (self.last, self.step, self.due) = (Some(i), self.step + 1, now() + PACE);
        self.question += 1;
        self.thinking = false;
        self.turn = other(self.turn);
        if self.discs.moves(self.turn).is_empty() {
            log(&format!("{} passes", if self.turn == BLACK { "black" } else { "white" }));
            self.turn = other(self.turn);
            if self.discs.moves(self.turn).is_empty() {
                self.over = true;
                log(&format!("game over: black {} white {}", self.discs.count(BLACK), self.discs.count(WHITE)));
                alovira::sound::play("done");
            }
        }
    }

    /// Goes back to the last position in which a person was to move.
    fn undo(&mut self) {
        while let Some((discs, turn)) = self.past.pop() {
            self.before = self.discs;
            (self.discs, self.turn, self.over, self.last) = (discs, turn, false, None);
            self.step += 1;
            self.question += 1;
            self.thinking = false;
            if !self.is_computers_turn() {
                break;
            }
        }
    }

    fn think(&mut self, ui: &mut Ui) {
        while let Ok((question, m)) = self.answers.1.try_recv() {
            if let Some(m) = m.filter(|_| question == self.question) {
                self.play(m);
            }
        }
        if !self.is_computers_turn() || self.thinking {
            return;
        }
        let wait = self.due.saturating_sub(now());
        if wait > 0 {
            return ui.ctx.request_repaint_after(Duration::from_millis(wait));
        }
        self.thinking = true;
        let (discs, level, question, tell) = (self.discs, self.mode, self.question, self.answers.0.clone());
        std::thread::spawn(move || {
            _ = tell.send((question, best_move(&discs, WHITE, level, &mut table::seed())));
            waker().wake();
        });
    }

    fn keys(&mut self, ui: &mut Ui) {
        if ui.ctx.has_keyboard() && ui.ctx.input.take_shortcut('z') {
            self.undo();
        }
        table::leave(ui);
        for k in table::keys(ui) {
            match (k, self.cursor) {
                (Key::Enter | Key::Space, _) if self.over => self.start(),
                (Key::Char('n'), _) => self.start(),
                (Key::Enter | Key::Space, Some(i)) if !self.is_computers_turn() => self.play(i),
                (Key::Enter | Key::Space, None) => self.cursor = Some(27),
                (k, at) => {
                    if let Some((dx, dy)) = table::arrow(k) {
                        let i = at.unwrap_or(27) as i32;
                        self.cursor = Some(if at.is_none() { 27 } else { ((i / 8 + dy).clamp(0, 7) * 8 + (i % 8 + dx).clamp(0, 7)) as usize });
                    }
                }
            }
        }
    }

    fn figures(&self) -> [(&'static str, String); 2] {
        [(tr("Black"), self.discs.count(BLACK).to_string()), (tr("White"), self.discs.count(WHITE).to_string())]
    }

    fn status(&self) -> &'static str {
        if self.is_computers_turn() {
            tr("The computer is thinking…")
        } else if self.turn == BLACK {
            tr("Black to move")
        } else {
            tr("White to move")
        }
    }
}

impl Program for Reversi {
    fn header(&mut self, ui: &mut Ui) {
        let modes = [tr("Easy"), tr("Medium"), tr("Hard"), tr("2 players")];
        let choices = [Choice { name: tr("Level"), options: &modes, chosen: self.mode }];
        match (Tools { figures: &self.figures(), choices: &choices, undo: Some(!self.past.is_empty()), ..Tools::default() }).show(ui) {
            Some(Act::Undo) => self.undo(),
            Some(Act::Choose(_, m)) => {
                self.mode = m;
                self.start();
            }
            Some(_) => self.start(),
            None => {}
        }
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.keys(ui);
        self.think(ui);
        let mut room = table::room(ui, &self.figures());
        room.max.y -= 18.0;
        let board = Board::fit(room, 8, 8);
        self.board(ui, &board);
        let ink = ui.surface.secondary();
        let foot = rect(room.min.x, board.rect.max.y + 10.0, room.width(), 22.0);
        if !self.over {
            let size = ui.ctx.theme.body_size;
            return table::label(ui, foot, self.status(), size, Weight::Semibold, ink, 1.0);
        }
        let (b, w) = (self.discs.count(BLACK), self.discs.count(WHITE));
        let title = match b.cmp(&w) {
            std::cmp::Ordering::Greater => tr("Black wins!"),
            std::cmp::Ordering::Less => tr("White wins!"),
            std::cmp::Ordering::Equal => tr("A draw"),
        };
        let text = format!("{} {b} · {} {w}", tr("Black"), tr("White"));
        if (Plate { icon: icons::TROPHY, title, text: &text, button: tr("New game") }).show(ui, room) {
            self.start();
        }
    }
}

impl Reversi {
    fn board(&mut self, ui: &mut Ui, board: &Board) {
        board.tray(ui);
        let hit = ui.interact(ui.id().with("board"), board.rect, Sense::Click);
        let over = hit.pointer.filter(|_| hit.hovered).and_then(|p| board.square(p)).map(|(x, y)| y * 8 + x);
        if hit.pressed {
            self.cursor = None;
        }
        if let Some(i) = over.filter(|_| hit.clicked && !self.is_computers_turn()) {
            self.play(i);
        }
        let c = board.cell;
        let [_, dark] = table::squares(&ui.ctx.theme);
        let accent = ui.ctx.theme.accent;
        let id = ui.id().with(("step", self.step));
        let t = ui.ctx.play(id, &Track::new(0.0).to(1.0, 0.28, Easing::IN_OUT));
        let legal = if self.is_computers_turn() || self.over { Vec::new() } else { self.discs.moves(self.turn) };
        for i in 0..64 {
            let r = board.place(i % 8, i / 8);
            let fill = if self.last == Some(i) { dark.lerp(accent, 0.5) } else { dark };
            ui.painter().inside(board.outline()).fill(r, Corners::Sharp, fill);
            ui.painter().inside(board.outline()).stroke(r.expand(0.5), Corners::Sharp, 1.0, dark.lerp(Color::BLACK, 0.25));
            let (now, was) = (self.discs.0[i], self.before.0[i]);
            if legal.contains(&i) {
                let size = if over == Some(i) { 0.5 } else { 0.24 };
                table::dot(&mut ui.painter(), r.center(), size * c, Color::BLACK.alpha(0.25));
            }
            let (shown, size) = match (was, now) {
                (_, EMPTY) => continue,
                (EMPTY, p) => (p, vec2(1.0, 1.0) * (0.5 + 0.5 * t)),
                (a, b) if a == b => (b, vec2(1.0, 1.0)),
                // It turns over: narrow in the middle of the way.
                (a, b) => (if t < 0.5 { a } else { b }, vec2((1.0 - 2.0 * t).abs().max(0.08), 1.0)),
            };
            let (top, low) = if shown == BLACK { (Color::hex(0x4a4a50), Color::hex(0x1b1b1f)) } else { (Color::WHITE, Color::hex(0xdcd8d0)) };
            let d = Rect::from_center_size(r.center(), size * (0.8 * c));
            let corners = Corners::Round(0.5 * d.width().min(d.height()));
            ui.painter().fill(d.translate(vec2(0.0, 0.03 * c)), corners, Color::BLACK.alpha(0.3));
            ui.painter().fill(d, corners, Paint::vertical(top, low));
        }
        if let Some(i) = self.cursor {
            table::mark(ui, board.place(i % 8, i / 8));
        }
    }
}

pub fn main() {
    let args = rt::args();
    if !args.is_empty() {
        std::process::exit(rules::run(&args));
    }
    log("ready");
    App::new("Reversi").size(640.0, 660.0).run_program(Reversi::new());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_goes_back_to_the_turn_of_the_user() {
        let mut g = Reversi::new();
        g.play(19);
        assert!(g.is_computers_turn());
        let m = g.discs.moves(WHITE)[0];
        g.play(m);
        g.undo();
        assert!(g.discs == Discs::start() && g.turn == BLACK && g.past.is_empty());
        g.play(19);
        g.start();
        assert!(g.discs == Discs::start() && !g.past.is_empty());
    }
}
