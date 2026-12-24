//! Chess: Thai chess (makruk) and international chess, against the computer, with a friend at the
//! same screen, or the computer against itself. The rules and the engine are in `libs/system/chess-rules`.

mod command;
mod pieces;
mod table;

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use alovira::prelude::*;
use alovira::{Command, Key, icons, kit, waker};
use chess_rules::search::{self, Found, Level};
use chess_rules::{BISHOP, FLAG_CASTLE, FLAG_EP, Game, KING, KNIGHT, Move, Outcome, PAWN, Position, QUEEN, ROOK, Variant, is_black, kind};

use table::{Act, Board, Choice, Plate, Tool, Tools, now};

/// Width of the column with the moves.
const SIDE: f32 = 224.0;
/// What stands below the board where there is no room for the column.
const FOOT: f32 = 30.0;
/// The computer does not play faster than this, or nobody could follow it.
const PACE: u64 = 450;

pub fn log(s: &str) {
    rt::log(&format!("chess: {s}"));
}

fn name_of(v: Variant) -> &'static str {
    if v == Variant::Makruk { "makruk" } else { "chess" }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Players {
    /// The user against the computer.
    One,
    Two,
    /// The computer against itself.
    None,
}

const PLAYERS: [Players; 3] = [Players::One, Players::Two, Players::None];
const LEVELS: [Level; 3] = [search::EASY, search::MEDIUM, search::HARD];

/// What changed on the board last, to show it as movement.
#[derive(Clone, Default)]
struct Step {
    /// Tells one step from the next.
    number: u64,
    /// From where to where. Castling moves two pieces.
    ways: Vec<(u8, u8)>,
    /// What was taken, and where.
    taken: Option<(u8, u8)>,
}

/// An answer of the computer, and the question it belongs to.
type Thought = (u64, Option<Found>);

struct Chess {
    game: Game,
    variant: Variant,
    players: usize,
    level: usize,
    /// The user has the black pieces.
    black: bool,
    flipped: bool,
    paused: bool,
    selected: Option<u8>,
    targets: Vec<Move>,
    /// A piece that is dragged, and where it began.
    dragged: Option<u8>,
    /// The square that the keys are on, once they were used.
    cursor: Option<u8>,
    last_cursor: u8,
    /// A pawn arrived. What does it become?
    choice: Vec<Move>,
    chosen: usize,
    step: Step,
    /// Counts the questions to the computer. Answers to older ones are not wanted any more.
    question: u64,
    thinking: bool,
    /// When the computer may play next.
    due: u64,
    note: String,
    /// The game before this one, in case a new one was a mistake: with its players and the side of
    /// the user.
    before: Option<(Game, Variant, usize, bool)>,
    thoughts: (Sender<Thought>, Receiver<Thought>),
}

impl Chess {
    fn new() -> Self {
        let mut c = Self {
            game: Game::new(Variant::Chess),
            variant: Variant::Chess,
            players: 0,
            level: 1,
            black: false,
            flipped: false,
            paused: false,
            selected: None,
            targets: Vec::new(),
            dragged: None,
            cursor: None,
            last_cursor: 12,
            choice: Vec::new(),
            chosen: 0,
            step: Step::default(),
            question: 0,
            thinking: false,
            due: 0,
            note: String::new(),
            before: None,
            thoughts: channel(),
        };
        c.start();
        c
    }

    /// Begins a game with these settings.
    fn change(&mut self, variant: Variant, players: usize, black: bool) {
        let old = std::mem::replace(&mut self.game, Game::new(variant));
        if !old.moves.is_empty() {
            self.before = Some((old, self.variant, self.players, self.black));
        }
        (self.variant, self.players, self.black) = (variant, players, black);
        self.start();
    }

    fn again(&mut self) {
        self.change(self.variant, self.players, self.black);
    }

    fn start(&mut self) {
        self.forget();
        self.step = Step { number: self.step.number + 1, ..Step::default() };
        (self.paused, self.note) = (false, String::new());
        self.flipped = self.players() == Players::One && self.black;
        self.last_cursor = if self.flipped { 52 } else { 12 };
        self.cursor = self.cursor.map(|_| self.last_cursor);
        self.due = now() + PACE;
        log(&format!("new {} game, {}", name_of(self.variant), ["you vs ai", "2 players", "ai vs ai"][self.players]));
    }

    fn players(&self) -> Players {
        PLAYERS[self.players]
    }

    /// Lets go of what belongs to the position on the board.
    fn forget(&mut self) {
        self.question += 1;
        self.thinking = false;
        self.selected = None;
        self.dragged = None;
        self.targets.clear();
        self.choice.clear();
    }

    /// Whether the computer plays the side that is to move.
    fn is_computers_turn(&self) -> bool {
        match self.players() {
            Players::None => true,
            Players::Two => false,
            Players::One => self.game.pos.black != self.black,
        }
    }

    fn play(&mut self, m: Move, dropped: bool) {
        let (before, san) = (self.game.pos.clone(), self.game.pos.san(m));
        if !self.game.play(m) {
            return;
        }
        log(&format!("{} {san}", if before.black { "black" } else { "white" }));
        self.forget();
        let mut step = step_of(&before, m);
        step.number = self.step.number + 1;
        if dropped {
            // The hand has moved it already.
            step.ways.retain(|w| w.0 != m.from);
        }
        self.step = step;
        self.due = now() + PACE;
        if let Some(o) = self.game.outcome() {
            log(&format!("game over after {} plies: {}", self.game.moves.len(), o.text()));
            alovira::sound::play("done");
        }
    }

    /// Goes back to the last position in which a person was to move.
    fn undo(&mut self) {
        if !self.can_undo() {
            return;
        }
        if self.game.moves.is_empty() || (self.players() == Players::One && self.black && self.game.moves.len() == 1) {
            if let Some((game, variant, players, black)) = self.before.take() {
                (self.game, self.variant, self.players, self.black) = (game, variant, players, black);
                self.forget();
                self.flipped = self.players() == Players::One && black;
                self.step = Step { number: self.step.number + 1, ..Step::default() };
                self.paused = self.players() == Players::None;
            }
            return;
        }
        let mut ways = Vec::new();
        loop {
            let Some(m) = self.game.moves.last().copied() else { break };
            self.game.undo();
            let back = step_of(&self.game.pos, m).ways;
            // The way back of a piece that moved twice begins where it is now.
            for (from, to) in back {
                match ways.iter_mut().find(|w: &&mut (u8, u8)| w.1 == to) {
                    Some(w) => w.1 = from,
                    None => ways.push((to, from)),
                }
            }
            if self.players() != Players::One || !self.is_computers_turn() {
                break;
            }
        }
        self.forget();
        self.step = Step { number: self.step.number + 1, ways, taken: None };
        self.paused = self.players() == Players::None;
        self.due = now() + PACE;
    }

    fn can_undo(&self) -> bool {
        self.before.is_some()
            || match self.players() {
                // The first move of the computer is not the user's to take back.
                Players::One if self.black => self.game.moves.len() > 1,
                _ => !self.game.moves.is_empty(),
            }
    }

    /// Lets the computer think when it is its turn, and plays what it found.
    fn think(&mut self, ui: &mut Ui) {
        while let Ok((question, found)) = self.thoughts.1.try_recv() {
            if question != self.question {
                continue;
            }
            self.thinking = false;
            if let Some(f) = found {
                self.note = format!("{} {} · {} {}", tr("depth"), f.depth, f.nodes, tr("positions"));
                self.play(f.mv, false);
            }
        }
        if self.thinking || !self.is_computers_turn() || self.game.outcome().is_some() || (self.players() == Players::None && self.paused) {
            return;
        }
        let wait = self.due.saturating_sub(now());
        if wait > 0 {
            return ui.ctx.request_repaint_after(Duration::from_millis(wait));
        }
        self.thinking = true;
        let (game, level, question, tell) = (self.game.clone(), LEVELS[self.level], self.question, self.thoughts.0.clone());
        std::thread::spawn(move || {
            _ = tell.send((question, search::best_move(&game, level, Some(&now), now())));
            waker().wake();
        });
    }

    fn act(&mut self, a: Act) {
        match a {
            Act::New => self.again(),
            Act::Undo => self.undo(),
            Act::Choose(0, k) => self.change([Variant::Makruk, Variant::Chess][k], self.players, self.black),
            Act::Choose(1, k) => self.change(self.variant, k, self.black),
            Act::Choose(2, k) => self.level = k,
            Act::Choose(_, k) => self.change(self.variant, self.players, k == 1),
            Act::Tool(0) => self.flipped = !self.flipped,
            Act::Tool(_) => self.pause(),
        }
    }

    fn pause(&mut self) {
        if self.players() == Players::None && self.game.outcome().is_none() {
            self.paused = !self.paused;
            if self.paused {
                self.question += 1;
                self.thinking = false;
            }
        }
    }

    /// Takes a piece, or puts the one that was taken there.
    fn touch(&mut self, sq: u8, dropped: bool) {
        if self.is_computers_turn() || self.game.outcome().is_some() {
            return;
        }
        let here: Vec<Move> = self.targets.iter().filter(|m| m.to == sq).copied().collect();
        match here.as_slice() {
            [] => {}
            [m] => return self.play(*m, dropped),
            _ => {
                // The strongest one first.
                self.choice = here;
                self.choice.sort_by_key(|m| std::cmp::Reverse(m.promo));
                self.chosen = 0;
                return;
            }
        }
        let p = self.game.pos.board[sq as usize];
        if p != 0 && is_black(p) == self.game.pos.black && self.selected != Some(sq) {
            self.selected = Some(sq);
            self.targets = self.game.pos.legal_moves().into_iter().filter(|m| m.from == sq).collect();
        } else {
            self.let_go();
        }
    }

    fn let_go(&mut self) {
        (self.selected, self.dragged) = (None, None);
        self.targets.clear();
    }

    fn keys(&mut self, ui: &mut Ui) {
        if ui.ctx.has_keyboard() {
            if ui.ctx.input.take_shortcut('z') {
                self.undo();
            }
            if ui.ctx.input.take_shortcut('c') && !self.game.notation.is_empty() {
                ui.ctx.command(Command::Copy(self.text()));
                ui.toast(tr("Copied the moves"));
            }
            for (i, c) in ['1', '2', '3'].into_iter().enumerate() {
                if ui.ctx.input.take_shortcut(c) {
                    self.act(Act::Choose(1, i));
                }
            }
        }
        if !self.choice.is_empty() {
            if ui.ctx.take_escape() {
                self.choice.clear();
            }
        } else if self.selected.is_some() {
            if ui.ctx.take_escape() {
                self.let_go();
            }
        } else {
            table::leave(ui);
        }
        for k in table::keys(ui) {
            if !self.choice.is_empty() {
                let n = self.choice.len();
                match k {
                    Key::Left | Key::Up => self.chosen = (self.chosen + n - 1) % n,
                    Key::Right | Key::Down => self.chosen = (self.chosen + 1) % n,
                    Key::Enter | Key::Space => self.promote(self.chosen),
                    _ => {}
                }
                continue;
            }
            match k {
                Key::Enter if self.game.outcome().is_some() => self.again(),
                Key::Char('n') => self.again(),
                Key::Char('f') => self.flipped = !self.flipped,
                Key::Char('p') => self.pause(),
                Key::Space if self.players() == Players::None => self.pause(),
                Key::Enter | Key::Space => match self.cursor {
                    Some(sq) => self.touch(sq, false),
                    None => self.cursor = Some(self.last_cursor),
                },
                _ => {
                    if let Some((dx, dy)) = table::arrow(k) {
                        let from = self.cursor.unwrap_or(self.last_cursor);
                        let sign = if self.flipped { -1 } else { 1 };
                        let (f, r) = (i32::from(from % 8) + sign * dx, i32::from(from / 8) - sign * dy);
                        // The first press only shows where it is.
                        self.cursor = Some(if self.cursor.is_none() { from } else { (r.clamp(0, 7) * 8 + f.clamp(0, 7)) as u8 });
                        self.last_cursor = self.cursor.unwrap_or(from);
                    }
                }
            }
        }
    }

    fn promote(&mut self, i: usize) {
        if let Some(m) = self.choice.get(i).copied() {
            self.play(m, false);
        }
    }

    /// The moves as people write them: "1. e4 e5 2. Nf3".
    fn text(&self) -> String {
        let pairs = self.game.notation.chunks(2).enumerate();
        pairs.map(|(i, pair)| format!("{}. {}", i + 1, pair.join(" "))).collect::<Vec<_>>().join(" ")
    }

    fn status(&self) -> String {
        if let Some(o) = self.game.outcome() {
            return title_of(o).into();
        }
        if self.paused {
            return tr("Paused").into();
        }
        if self.is_computers_turn() && self.players() == Players::One {
            return tr("The computer is thinking…").into();
        }
        let who = tr(if self.game.pos.black { "Black to move" } else { "White to move" });
        if self.game.pos.in_check() { format!("{who} · {}", tr("check!")) } else { who.into() }
    }

    fn column_row(&self, sq: u8) -> (usize, usize) {
        let (f, r) = (usize::from(sq % 8), usize::from(sq / 8));
        if self.flipped { (7 - f, r) } else { (f, 7 - r) }
    }

    fn square(&self, board: &Board, p: Vec2) -> Option<u8> {
        let (x, y) = board.square(p)?;
        Some(if self.flipped { (y * 8 + 7 - x) as u8 } else { ((7 - y) * 8 + x) as u8 })
    }
}

/// How the pieces move with `m` in a position.
fn step_of(before: &Position, m: Move) -> Step {
    let mut ways = vec![(m.from, m.to)];
    if m.flags & FLAG_CASTLE != 0 {
        let row = m.from / 8 * 8;
        ways.push(if m.to > m.from { (row + 7, row + 5) } else { (row, row + 3) });
    }
    let at = if m.flags & FLAG_EP != 0 { m.from / 8 * 8 + m.to % 8 } else { m.to };
    let piece = before.board[usize::from(at)];
    Step { number: 0, ways, taken: (piece != 0 && at != m.from).then_some((at, piece)) }
}

fn title_of(o: Outcome) -> &'static str {
    match o {
        Outcome::Checkmate { black_won: true } => tr("Black wins!"),
        Outcome::Checkmate { black_won: false } => tr("White wins!"),
        _ => tr("A draw"),
    }
}

fn reason_of(o: Outcome) -> &'static str {
    tr(match o {
        Outcome::Checkmate { .. } => "The king is caught: checkmate.",
        Outcome::Stalemate => "Stalemate: no legal move is left.",
        Outcome::MoveLimit => "Nothing was taken and no pawn moved for too long.",
        Outcome::Repetition => "The same position came three times.",
        Outcome::Insufficient => "Nobody has enough pieces left to win.",
    })
}

/// What a side has lost, the strongest first, and how much more it has than the other one, in pawns.
fn lost(pos: &Position, v: Variant, black: bool) -> (Vec<u8>, i32) {
    let count = |p: &Position, k: u8, black: bool| p.board.iter().filter(|&&p| p != 0 && kind(p) == k && is_black(p) == black).count();
    let start = Position::start(v);
    let mut gone = Vec::new();
    let mut ahead = 0;
    for k in [QUEEN, ROOK, BISHOP, KNIGHT, PAWN] {
        let worth = match (k, v) {
            (QUEEN, Variant::Chess) => 9,
            (QUEEN, Variant::Makruk) => 2,
            (ROOK, _) => 5,
            (PAWN, _) => 1,
            _ => 3,
        };
        ahead += worth * (count(pos, k, black) as i32 - count(pos, k, !black) as i32);
        gone.extend(std::iter::repeat_n(k, count(&start, k, black).saturating_sub(count(pos, k, black))));
    }
    (gone, ahead)
}

impl Program for Chess {
    fn header(&mut self, ui: &mut Ui) {
        let (games, players) = ([tr("Thai chess"), tr("International")], [tr("You vs AI"), tr("2 players"), tr("AI vs AI")]);
        let (levels, sides) = ([tr("Easy"), tr("Medium"), tr("Hard")], [tr("White"), tr("Black")]);
        let choices = [
            Choice { name: tr("Game"), options: &games, chosen: usize::from(self.variant == Variant::Chess) },
            Choice { name: tr("Players"), options: &players, chosen: self.players },
            Choice { name: tr("Computer level"), options: &levels, chosen: self.level },
            Choice { name: tr("You play"), options: &sides, chosen: usize::from(self.black) },
        ];
        let used = match self.players() {
            Players::One => 4,
            Players::Two => 2,
            Players::None => 3,
        };
        let watching = self.players() == Players::None;
        let (icon, name) = if self.paused { (Icon::Play, tr("Resume")) } else { (Icon::Pause, tr("Pause")) };
        let more = [
            Tool { icon: icons::FLIP_VERTICAL, name: tr("Flip board"), keys: "F", on: true },
            Tool { icon, name, keys: "P", on: self.game.outcome().is_none() },
        ];
        let tools = Tools { choices: &choices[..used], more: &more[..1 + usize::from(watching)], undo: Some(self.can_undo()), ..Tools::default() };
        if let Some(a) = tools.show(ui) {
            self.act(a);
        }
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.keys(ui);
        self.think(ui);
        let all = ui.area();
        let beside = all.width() >= kit::NARROW.min(all.height() + SIDE);
        let id = ui.id();
        let room = if beside {
            // Both stay together in the middle of a very wide window.
            let left = (0.5 * (all.width() - all.height() - SIDE)).max(0.0);
            ui.at(id.with("side"), rect(all.max.x - SIDE - left, all.min.y, SIDE, all.height()), |ui| self.side(ui));
            rect(all.min.x + left, all.min.y, all.width() - SIDE - 2.0 * left, all.height())
        } else {
            ui.at(id.with("foot"), rect(all.min.x, all.max.y - FOOT, all.width(), FOOT), |ui| self.foot(ui));
            rect(all.min.x, all.min.y, all.width(), all.height() - FOOT + 6.0)
        };
        self.board(ui, room);
        if let Some(o) = self.game.outcome() {
            let plate = Plate { icon: icons::CHESS, title: title_of(o), text: reason_of(o), button: tr("New game") };
            // The king that is caught stays visible.
            let low = self.column_row(self.game.pos.king(self.game.pos.black)).1 > 4;
            let above = rect(room.min.x, room.min.y, room.width(), 0.5 * room.height());
            if plate.show(ui, if low { above } else { room }) {
                self.again();
            }
        }
    }
}

impl Chess {
    fn board(&mut self, ui: &mut Ui, room: Rect) {
        let board = Board::fit(room.shrink(table::MARGIN), 8, 8);
        board.tray(ui);
        let id = ui.id().with("board");
        let r = ui.interact(id, board.rect, Sense::Drag);
        let over = r.pointer.filter(|_| r.hovered || r.held).and_then(|p| self.square(&board, p));
        let open = self.choice.is_empty();
        if r.pressed && open {
            self.cursor = None;
            if let Some(sq) = over {
                self.last_cursor = sq;
                let was = self.selected;
                self.touch(sq, false);
                self.dragged = self.selected.or(was.filter(|w| *w == sq));
                if was == Some(sq) && self.selected.is_none() {
                    // A second click lets go, but it may also be the start of another drag.
                    self.touch(sq, false);
                    self.dragged = Some(sq);
                    ui.ctx.set(id, true);
                } else {
                    ui.ctx.set(id, false);
                }
            }
        }
        let far = r.pointer.is_some_and(|p| p.distance(ui.ctx.input.press_origin) > 5.0);
        if r.released
            && let Some(from) = self.dragged.take()
            && open
        {
            match over.or_else(|| r.pointer.and_then(|p| self.square(&board, p))) {
                Some(sq) if sq != from => {
                    if self.targets.iter().any(|m| m.to == sq) {
                        self.touch(sq, true);
                    }
                }
                _ if ui.ctx.get::<bool>(id) && !far => self.let_go(),
                _ => {}
            }
        }
        if !open && r.pressed {
            self.choice.clear();
        }
        let mine = |p: u8| p != 0 && is_black(p) == self.game.pos.black && !self.is_computers_turn() && self.game.outcome().is_none();
        if over.is_some_and(|sq| mine(self.game.pos.board[usize::from(sq)]) || self.targets.iter().any(|m| m.to == sq)) {
            ui.ctx.set_cursor(if self.dragged.is_some() && far { Cursor::Grab } else { Cursor::Hand });
        }
        self.ground(ui, &board, over);
        self.pieces(ui, &board, r.pointer.filter(|_| r.held && far));
        if let Some(sq) = self.cursor {
            let (x, y) = self.column_row(sq);
            table::mark(ui, board.place(x, y));
        }
        self.promotion(ui, &board);
    }

    /// The squares, with marks on those that matter.
    fn ground(&self, ui: &mut Ui, board: &Board, over: Option<u8>) {
        let [light, dark] = table::squares(&ui.ctx.theme);
        let (accent, danger) = (ui.ctx.theme.accent, ui.ctx.theme.danger);
        let lines = self.variant == Variant::Makruk;
        let last = self.game.moves.last().copied();
        let check = self.game.pos.in_check().then(|| self.game.pos.king(self.game.pos.black));
        let small = TextStyle::new((0.17 * board.cell).clamp(8.0, 14.0)).weight(Weight::Semibold);
        for sq in 0..64u8 {
            let (x, y) = self.column_row(sq);
            let r = board.place(x, y);
            let is_dark = (sq % 8 + sq / 8).is_multiple_of(2);
            let own = if is_dark && !lines { dark } else { light };
            let mut color = own;
            if last.is_some_and(|m| m.from == sq || m.to == sq) {
                color = color.lerp(accent, 0.45);
            }
            if self.selected == Some(sq) {
                color = color.lerp(accent, 0.7);
            }
            if check == Some(sq) {
                color = color.lerp(danger, 0.6);
            }
            ui.painter().inside(board.outline()).fill(r, Corners::Sharp, color);
            if lines {
                // Thai boards have one color and lines.
                ui.painter().inside(board.outline()).stroke(r.expand(0.5), Corners::Sharp, 1.0, dark.lerp(Color::BLACK, 0.25));
            }
            let other = if lines || !is_dark { dark.lerp(Color::BLACK, 0.3) } else { light };
            if x == 0 {
                let l = ui.layout_text(&(sq / 8 + 1).to_string(), &small, None);
                ui.painter().text(r.min + vec2(3.0, 1.0), &l, other);
            }
            if y == 7 {
                let l = ui.layout_text(&char::from(b'a' + sq % 8).to_string(), &small, None);
                ui.painter().text(r.max - l.size - vec2(3.0, 1.0), &l, other);
            }
            if self.targets.iter().any(|m| m.to == sq) {
                let ink = Color::BLACK.alpha(if over == Some(sq) { 0.45 } else { 0.24 });
                if self.game.pos.board[usize::from(sq)] == 0 {
                    table::dot(&mut ui.painter(), r.center(), 0.3 * board.cell, ink);
                } else {
                    // Around what can be taken.
                    ui.painter().stroke(r.shrink(0.04 * board.cell), Corners::Round(0.46 * board.cell), 0.09 * board.cell, ink);
                }
            }
        }
    }

    fn pieces(&self, ui: &mut Ui, board: &Board, held: Option<Vec2>) {
        let id = ui.id().with(("step", self.step.number));
        let t = ui.ctx.play(id, &Track::new(0.0).to(1.0, 0.2, Easing::IN_OUT));
        let place = |sq: u8| {
            let (x, y) = self.column_row(sq);
            board.place(x, y)
        };
        if let Some((sq, p)) = self.step.taken.filter(|_| t < 1.0) {
            ui.faded(1.0 - t, |ui| pieces::draw(ui, place(sq), p, self.variant));
        }
        // What moves is drawn last, above the others.
        for moving in [false, true] {
            for sq in 0..64u8 {
                let p = self.game.pos.board[usize::from(sq)];
                let way = self.step.ways.iter().find(|w| w.1 == sq).filter(|_| t < 1.0);
                let taken = held.is_some() && self.dragged == Some(sq);
                if p == 0 || (way.is_some() || taken) != moving {
                    continue;
                }
                let r = match (way, held) {
                    (_, Some(at)) if taken => Rect::from_center_size(at, Vec2::splat(1.12 * board.cell)),
                    (Some(w), _) => place(w.0).lerp(place(sq), t),
                    _ => place(sq),
                };
                pieces::draw(ui, r, p, self.variant);
            }
        }
    }

    /// Asks what a pawn becomes.
    fn promotion(&mut self, ui: &mut Ui, board: &Board) {
        let Some(first) = self.choice.first().copied() else { return };
        let n = self.choice.len();
        let (x, y) = self.column_row(first.to);
        let (cell, width) = (board.cell, board.cell * n as f32);
        let left = (board.place(x, y).center().x - 0.5 * width).clamp(board.rect.min.x, (board.rect.max.x - width).max(board.rect.min.x));
        let top = if y == 0 { board.rect.min.y + 1.15 * cell } else { board.rect.max.y - 2.15 * cell };
        let r = rect(left, top, width, cell);
        let id = ui.id().with("promotion");
        let corners = ui.ctx.theme.corners(14.0, r.size());
        let [light, _] = table::squares(&ui.ctx.theme);
        let accent = ui.ctx.theme.accent;
        ui.painter().shadow(r, corners, 24.0, Color::BLACK.alpha(0.4));
        ui.painter().fill(r.expand(4.0), corners, light);
        let mut picked = None;
        for (i, m) in self.choice.iter().enumerate() {
            let at = rect(r.min.x + i as f32 * cell, r.min.y, cell, cell);
            let hit = ui.interact(id.with(i), at, Sense::Click);
            if i == self.chosen || hit.hovered {
                ui.painter().fill(at.shrink(2.0), Corners::Smooth(0.15 * cell), accent.alpha(if i == self.chosen { 0.6 } else { 0.3 }));
            }
            let piece = m.promo | (self.game.pos.board[usize::from(m.from)] & chess_rules::BLACK);
            pieces::draw(ui, at, piece, self.variant);
            if hit.tooltip(ui, tr(pieces::name(m.promo, self.variant))).clicked {
                picked = Some(i);
            }
        }
        if let Some(i) = picked {
            self.promote(i);
        }
    }

    /// Who is to move, what was taken, and the moves.
    fn side(&self, ui: &mut Ui) {
        ui.padded(Insets { left: 0.0, top: 20.0, right: 16.0, bottom: 16.0 }, |ui| {
            ui.spacing = 10.0;
            let top = !self.flipped;
            self.player(ui, top);
            self.player(ui, !top);
            ui.space(2.0);
            ui.strong(self.status());
            if !self.note.is_empty() && self.players() != Players::Two {
                ui.caption(self.note.as_str());
            }
            ui.separator();
            if self.game.notation.is_empty() {
                ui.caption(tr("The moves of the game will stand here."));
                return;
            }
            let rows = self.game.notation.len().div_ceil(2);
            ui.spacing = 0.0;
            Scroll::vertical().id("moves").stick_to_end().show_rows(ui, 24.0, rows, |ui, shown| {
                for i in shown {
                    self.pair(ui, i);
                }
            });
        });
    }

    /// A move of each side.
    fn pair(&self, ui: &mut Ui, i: usize) {
        let r = ui.allocate(vec2(ui.available_width(), 24.0));
        let (faint, ink, mark) = (ui.surface.tertiary(), ui.surface.text(), ui.surface.fill());
        let (body, strong) = (ui.ctx.theme.body().max_lines(1), ui.ctx.theme.body().max_lines(1).weight(Weight::Semibold));
        let number = ui.layout_text(&format!("{}.", i + 1), &body, None);
        ui.painter().text(vec2(r.min.x + 4.0, r.min.y + 3.0), &number, faint);
        for k in 0..2 {
            let Some(san) = self.game.notation.get(2 * i + k) else { continue };
            let last = 2 * i + k + 1 == self.game.notation.len();
            let l = ui.layout_text(san, if last { &strong } else { &body }, Some(80.0));
            let x = r.min.x + 40.0 + 78.0 * k as f32;
            if last {
                ui.painter().fill(rect(x - 7.0, r.min.y, l.size.x + 14.0, 23.0), Corners::Round(7.0), mark);
            }
            ui.painter().text(vec2(x, r.min.y + 3.0), &l, ink);
        }
    }

    /// A side: its king, its name, and what the other one took from it.
    fn player(&self, ui: &mut Ui, black: bool) {
        let r = ui.allocate(vec2(ui.available_width(), 48.0));
        let turn = self.game.pos.black == black && self.game.outcome().is_none();
        let (ink, faint, fill, accent) = (ui.surface.text(), ui.surface.secondary(), ui.surface.fill(), ui.ctx.theme.accent);
        ui.painter().fill(r, Corners::Smooth(12.0), fill);
        if turn {
            ui.painter().stroke(r, Corners::Smooth(12.0), 2.0, accent);
        }
        pieces::draw(ui, rect(r.min.x + 6.0, r.min.y + 6.0, 36.0, 36.0), KING | if black { chess_rules::BLACK } else { 0 }, self.variant);
        let own = match self.players() {
            Players::Two => String::new(),
            Players::One if self.black == black => format!(" · {}", tr("You")),
            _ => format!(" · {}", tr("Computer")),
        };
        let name = format!("{}{own}", tr(if black { "Black" } else { "White" }));
        let style = ui.ctx.theme.body().weight(Weight::Semibold).max_lines(1);
        let name = ui.layout_text(&name, &style, Some(r.width() - 56.0));
        // What this side has taken belongs to the other one.
        let (gone, _) = lost(&self.game.pos, self.variant, !black);
        let ahead = lost(&self.game.pos, self.variant, black).1;
        let y = if gone.is_empty() { r.center().y - 0.5 * name.size.y } else { r.min.y + 6.0 };
        ui.painter().text(vec2(r.min.x + 48.0, y), &name, ink);
        if ahead > 0 {
            let l = ui.layout_text(&format!("+{ahead}"), &TextStyle::new(11.0), None);
            ui.painter().text(vec2(r.max.x - 8.0 - l.size.x, r.min.y + 8.0), &l, faint);
        }
        let step = ((r.width() - 74.0) / gone.len().max(1) as f32).min(13.0);
        for (i, k) in gone.iter().enumerate() {
            let at = rect(r.min.x + 45.0 + step * i as f32, r.max.y - 23.0, 19.0, 19.0);
            pieces::draw(ui, at, k | if black { 0 } else { chess_rules::BLACK }, self.variant);
        }
    }

    /// The same in one line, for a small window.
    fn foot(&self, ui: &mut Ui) {
        let all = ui.area().shrink(4.0);
        let (ink, faint) = (ui.surface.text(), ui.surface.secondary());
        let strong = ui.ctx.theme.body().weight(Weight::Semibold).max_lines(1);
        let l = ui.layout_text(&self.status(), &strong, Some(all.width() - 24.0));
        ui.painter().text(vec2(all.min.x + 12.0, all.min.y), &l, ink);
        let from = self.game.notation.len().saturating_sub(4) / 2 * 2;
        let moves: Vec<String> = self.game.notation[from..].chunks(2).enumerate().map(|(i, p)| format!("{}. {}", from / 2 + i + 1, p.join(" "))).collect();
        let room = all.width() - 48.0 - l.size.x;
        let moves = ui.layout_text(&moves.join("  "), &ui.ctx.theme.body().max_lines(1), None);
        if moves.size.x <= room {
            ui.painter().text(vec2(all.max.x - 12.0 - moves.size.x, all.min.y), &moves, faint);
        }
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let args = rt::args();
    if !args.is_empty() {
        std::process::exit(command::run(&args));
    }
    App::new("Chess").size(860.0, 620.0).run_program(Chess::new());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(moves: &[&str]) -> Game {
        let mut g = Game::new(Variant::Chess);
        for m in moves {
            let mv = g.pos.parse_move(m).unwrap_or_else(|| panic!("{m} in {}", g.pos.fen()));
            assert!(g.play(mv));
        }
        g
    }

    #[test]
    fn castling_moves_two_pieces_and_en_passant_takes_beside() {
        let g = game(&["e4", "e5", "Nf3", "Nc6", "Bc4", "Bc5"]);
        let m = g.pos.parse_move("O-O").expect("castling");
        assert_eq!(step_of(&g.pos, m).ways, [(4, 6), (7, 5)]);
        let g = game(&["e4", "a6", "e5", "d5"]);
        let m = g.pos.parse_move("exd6").expect("en passant");
        let s = step_of(&g.pos, m);
        assert_eq!((s.ways, s.taken), (vec![(36, 43)], Some((35, PAWN | chess_rules::BLACK))));
    }

    #[test]
    fn what_was_taken_is_counted() {
        let g = game(&["e4", "d5", "exd5", "Qxd5", "Nc3", "Qxg2"]);
        assert_eq!(lost(&g.pos, Variant::Chess, false), (vec![PAWN, PAWN], -1));
        assert_eq!(lost(&g.pos, Variant::Chess, true), (vec![PAWN], 1));
    }

    #[test]
    fn undo_goes_back_to_the_turn_of_the_user() {
        let mut c = Chess::new();
        assert!(!c.can_undo());
        c.game = game(&["e4", "e5", "Nf3"]);
        c.undo();
        assert_eq!(c.game.moves.len(), 2, "the computer had not answered yet");
        c.undo();
        assert_eq!(c.game.moves.len(), 0);
        c.black = true;
        c.game = game(&["e4"]);
        c.undo();
        assert_eq!(c.game.moves.len(), 1, "the first move of the computer stays");
    }

    #[test]
    fn a_new_game_by_mistake_can_be_undone() {
        let mut c = Chess::new();
        c.game = game(&["e4", "e5"]);
        c.act(Act::Choose(0, 0));
        assert_eq!((c.variant, c.game.moves.len(), c.can_undo()), (Variant::Makruk, 0, true));
        c.undo();
        assert_eq!((c.variant, c.game.moves.len()), (Variant::Chess, 2));
        c.undo();
        assert!(!c.can_undo());
    }

    #[test]
    fn a_pawn_that_arrives_asks_what_it_becomes() {
        let mut c = Chess::new();
        c.players = 1;
        c.game = Game::from_position(Position::from_fen("7k/P7/8/8/8/8/8/K7 w - - 0 1", Variant::Chess).expect("a position"));
        c.touch(48, false);
        c.touch(56, false);
        assert_eq!(c.choice.iter().map(|m| m.promo).collect::<Vec<_>>(), [QUEEN, ROOK, BISHOP, KNIGHT]);
        c.promote(3);
        assert_eq!(c.game.pos.board[56], KNIGHT);
    }

    #[test]
    fn answers_to_an_old_question_are_not_played() {
        let mut c = Chess::new();
        let old = c.question;
        c.again();
        assert_ne!(old, c.question);
        assert_eq!(c.text(), "");
        c.game = game(&["e4", "e5", "Nf3"]);
        assert_eq!(c.text(), "1. e4 e5 2. Nf3");
    }
}
