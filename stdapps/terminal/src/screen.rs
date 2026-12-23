//! What a terminal shows: rows of cells, written by programs with the usual control codes.

use std::collections::VecDeque;

/// Rows kept above the visible ones.
const MAX_ROWS: usize = 6_000;
/// More numbers in one control code are ignored.
const MAX_ARGS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Ink {
    #[default]
    Usual,
    /// One of the 256 of a terminal.
    Index(u8),
    Rgb(u8, u8, u8),
}

pub mod bits {
    pub const BOLD: u8 = 1;
    pub const DIM: u8 = 2;
    pub const ITALIC: u8 = 4;
    pub const UNDERLINE: u8 = 8;
    pub const REVERSE: u8 = 16;
    pub const HIDDEN: u8 = 32;
    pub const STRIKE: u8 = 64;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Style {
    pub ink: Ink,
    pub ground: Ink,
    pub bits: u8,
}

/// One place of the grid. The second half of a wide sign is [`Cell::TAIL`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    /// Signs above and below it, as Thai has them. `\0` is none.
    pub marks: [char; 2],
    pub style: Style,
}

impl Cell {
    const BLANK: Self = Self { ch: ' ', marks: ['\0'; 2], style: Style { ink: Ink::Usual, ground: Ink::Usual, bits: 0 } };
    pub const TAIL: char = '\0';

    /// A sign as it is typed, without a style.
    pub fn of(ch: char) -> Self {
        Self { ch, ..Self::BLANK }
    }

    fn blank(style: Style) -> Self {
        // Emptied places keep the ground, but nothing is written on them.
        Self { style: Style { ground: style.ground, ..Style::default() }, ..Self::BLANK }
    }

    pub fn push_to(&self, out: &mut String) {
        if self.ch != Self::TAIL {
            out.push(self.ch);
            out.extend(self.marks.iter().filter(|c| **c != '\0'));
        }
    }
}

/// What a row is, besides text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind<B> {
    Text,
    /// The pieces of a prompt, which take this row and the next one.
    Band(Box<B>),
    /// The lower half of the band.
    Foot,
    /// A line that was typed. So many cells in front of it are the sign of the prompt.
    Command(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row<B> {
    pub cells: Vec<Cell>,
    /// It goes on from the row above, where the window was too narrow.
    pub joined: bool,
    pub kind: Kind<B>,
}

impl<B> Row<B> {
    fn new() -> Self {
        Self { cells: Vec::new(), joined: false, kind: Kind::Text }
    }

    fn put(&mut self, x: usize, c: Cell) {
        if self.cells.len() <= x {
            self.cells.resize(x + 1, Cell::BLANK);
        }
        self.cells[x] = c;
    }

    /// Cells before the text: the sign of the prompt.
    pub fn lead(&self) -> usize {
        if let Kind::Command(n) = self.kind { n } else { 0 }
    }
}

/// Columns that a sign takes.
pub fn width(c: char) -> usize {
    match c as u32 {
        0x20..0x300 => 1,
        0x300..=0x36f | 0xe31 | 0xe34..=0xe3a | 0xe47..=0xe4e | 0xeb1 | 0xeb4..=0xebc | 0xec8..=0xece => 0,
        0x200b..=0x200f | 0x2028..=0x202e | 0x2060..=0x2064 | 0x20d0..=0x20f0 | 0xfe00..=0xfe0f | 0xfeff | 0xe0100..=0xe01ef => 0,
        0x483..=0x489 | 0x591..=0x5bd | 0x610..=0x61a | 0x64b..=0x65f | 0x670 | 0x93c | 0x941..=0x948 | 0x94d | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff => 0,
        0x1100..=0x115f | 0x2e80..=0x303e | 0x3041..=0xa4cf | 0xac00..=0xd7a3 | 0xf900..=0xfaff | 0xfe30..=0xfe6f | 0xff00..=0xff60 | 0xffe0..=0xffe6 => 2,
        0x1f300..=0x1f64f | 0x1f680..=0x1f6ff | 0x1f900..=0x1f9ff | 0x1fa70..=0x1faff | 0x20000..=0x3fffd => 2,
        _ => 1,
    }
}

/// Columns that a text takes.
pub fn columns(s: &str) -> usize {
    s.chars().map(width).sum()
}

#[derive(Debug, Clone)]
struct Grid<B> {
    rows: VecDeque<Row<B>>,
    /// The first row that programs can still write to.
    top: usize,
    /// The caret, from `top`.
    y: usize,
    x: usize,
    saved: (usize, usize, Style),
    /// The part that scrolls, from `top`; the second number is the row after it.
    part: Option<(usize, usize)>,
}

impl<B> Grid<B> {
    fn new() -> Self {
        Self { rows: VecDeque::new(), top: 0, y: 0, x: 0, saved: (0, 0, Style::default()), part: None }
    }

    fn at(&mut self, y: usize) -> &mut Row<B> {
        let i = self.top + y;
        while self.rows.len() <= i {
            self.rows.push_back(Row::new());
        }
        &mut self.rows[i]
    }
}

#[derive(Debug, Clone, Default)]
enum Read {
    #[default]
    Text,
    Escape,
    /// The numbers so far, and signs in front of or after them.
    Code(Vec<u16>, u8),
    /// A text for the terminal, such as a title. It ends with a bell or `ESC \`.
    Told(bool),
    /// One more byte belongs to it.
    Skip,
}

/// A place in what is shown: the row since the terminal was opened, and the column.
pub type Place = (u64, usize);

/// The screen, whose prompts carry a `B`.
#[derive(Debug)]
pub struct Screen<B> {
    main: Grid<B>,
    /// Programs that fill the window draw on a screen of their own.
    other: Option<Grid<B>>,
    cols: usize,
    lines: usize,
    style: Style,
    read: Read,
    /// The beginning of a sign whose bytes did not arrive together.
    part: Vec<u8>,
    /// Rows that went away at the top.
    gone: u64,
    pub caret_shown: bool,
    /// The program wants the arrows as `ESC O` instead of `ESC [`.
    pub arrows: bool,
    /// Changes when places mean something else than before.
    pub epoch: u64,
    /// Grows with every change.
    pub version: u64,
}

impl<B: Clone> Screen<B> {
    pub fn new(cols: usize, lines: usize) -> Self {
        Self {
            main: Grid::new(),
            other: None,
            cols: cols.max(2),
            lines: lines.max(1),
            style: Style::default(),
            read: Read::Text,
            part: Vec::new(),
            gone: 0,
            caret_shown: true,
            arrows: false,
            epoch: 0,
            version: 0,
        }
    }

    pub fn size(&self) -> (usize, usize) {
        (self.cols, self.lines)
    }

    /// Whether a program fills the window.
    pub fn is_full(&self) -> bool {
        self.other.is_some()
    }

    fn grid(&self) -> &Grid<B> {
        self.other.as_ref().unwrap_or(&self.main)
    }

    fn grid_mut(&mut self) -> &mut Grid<B> {
        self.other.as_mut().unwrap_or(&mut self.main)
    }

    pub fn len(&self) -> usize {
        self.grid().rows.len()
    }

    pub fn row(&self, i: usize) -> Option<&Row<B>> {
        self.grid().rows.get(i)
    }

    /// The number of the first row, as in [`Place`].
    pub fn first(&self) -> u64 {
        if self.other.is_some() { 0 } else { self.gone }
    }

    /// The first of the rows that programs write to.
    pub fn top(&self) -> usize {
        self.grid().top
    }

    /// Row and column of the caret.
    pub fn caret(&self) -> (usize, usize) {
        let g = self.grid();
        (g.top + g.y, g.x)
    }

    // ---- For the shell ----

    /// Writes a text where the caret is; `\n` begins a new row.
    pub fn print(&mut self, text: &str, style: Style) {
        let old = std::mem::replace(&mut self.style, style);
        for (i, part) in text.split('\n').enumerate() {
            if i > 0 {
                self.grid_mut().x = 0;
                self.down();
            }
            for c in part.chars() {
                match c {
                    '\t' => self.tab(),
                    c if (c as u32) < 0x20 || c == '\x7f' => {}
                    c => self.put(c),
                }
            }
        }
        self.style = old;
        self.version += 1;
    }

    /// Goes to a row that is empty.
    pub fn fresh(&mut self) {
        if self.grid().x > 0 {
            self.print("\n", Style::default());
        }
    }

    /// Adds a prompt with the line that was typed. `sign` is what stands before the line.
    pub fn command(&mut self, band: B, sign: &str, line: &str) {
        self.fresh();
        let blank = self.grid().rows.len() > self.grid().top + self.grid().y;
        if blank {
            // The row of the caret is there already, and empty.
            let (top, y) = (self.main.top, self.main.y);
            self.main.rows.truncate(top + y);
        }
        for kind in [Kind::Band(Box::new(band)), Kind::Foot] {
            let g = self.grid_mut();
            let y = g.y;
            g.at(y).kind = kind;
            g.x = 0;
            self.down();
        }
        let lead = columns(sign);
        let y = self.grid().y;
        self.grid_mut().at(y).kind = Kind::Command(lead);
        self.print(sign, Style::default());
        self.print(line, Style::default());
        self.print("\n", Style::default());
    }

    /// Ends the output of a program: the next prompt begins in a row of its own.
    pub fn settle(&mut self) {
        if self.other.take().is_some() {
            self.epoch += 1;
        }
        (self.read, self.style) = (Read::Text, Style::default());
        self.part.clear();
        (self.caret_shown, self.arrows, self.main.part) = (true, false, None);
        self.fresh();
        let at = self.main.top + self.main.y;
        // What a program left below the caret stays.
        let used = self.main.rows.iter().rposition(|r| !r.cells.is_empty()).map_or(0, |i| i + 1);
        let end = at.max(used.min(self.main.rows.len()));
        self.main.rows.truncate(end);
        self.main.y = end - self.main.top;
        self.keep_caret_in();
        self.version += 1;
    }

    pub fn clear(&mut self) {
        self.main = Grid::new();
        self.epoch += 1;
        self.version += 1;
    }

    // ---- Size ----

    pub fn set_size(&mut self, cols: usize, lines: usize) {
        let (cols, lines) = (cols.max(2), lines.max(1));
        if (cols, lines) == (self.cols, self.lines) {
            return;
        }
        let narrower = cols != self.cols;
        (self.cols, self.lines) = (cols, lines);
        self.version += 1;
        if narrower {
            self.epoch += 1;
            join_again(&mut self.main, cols);
        }
        // The rows that programs can write to are the last ones.
        let at = self.main.top + self.main.y;
        let end = self.main.rows.len().max(at + 1);
        self.main.top = end.saturating_sub(lines).min(at);
        self.main.y = at - self.main.top;
        self.main.part = None;
        if let Some(g) = &mut self.other {
            g.rows.truncate(lines);
            g.part = None;
            (g.x, g.y) = (g.x.min(cols), g.y.min(lines - 1));
        }
        self.drop_old();
    }

    fn keep_caret_in(&mut self) {
        let lines = self.lines;
        let g = self.grid_mut();
        if g.y >= lines {
            g.top += g.y - lines + 1;
            g.y = lines - 1;
        }
    }

    fn drop_old(&mut self) {
        let much = self.main.rows.len().saturating_sub(MAX_ROWS).min(self.main.top);
        if much > 0 {
            self.main.rows.drain(..much);
            self.main.top -= much;
            self.gone += much as u64;
        }
    }

    // ---- Writing ----

    fn put(&mut self, c: char) {
        let (w, cols, style) = (width(c), self.cols, self.style);
        let y = self.grid().y;
        if w == 0 {
            let g = self.grid_mut();
            let x = g.x;
            let row = g.at(y);
            let at = if x > 1 && row.cells.get(x - 1).is_some_and(|c| c.ch == Cell::TAIL) { x.checked_sub(2) } else { x.checked_sub(1) };
            if let Some(cell) = at.and_then(|x| row.cells.get_mut(x))
                && let Some(free) = cell.marks.iter_mut().find(|m| **m == '\0')
            {
                *free = c;
            }
            return;
        }
        if self.grid().x + w > cols {
            self.grid_mut().x = 0;
            self.down();
            let g = self.grid_mut();
            let y = g.y;
            g.at(y).joined = true;
        }
        let g = self.grid_mut();
        let (x, y) = (g.x, g.y);
        let row = g.at(y);
        // Half of a wide sign is none.
        if row.cells.get(x).is_some_and(|c| c.ch == Cell::TAIL) && x > 0 {
            row.cells[x - 1].ch = ' ';
        }
        if let Some(after) = row.cells.get_mut(x + w).filter(|c| c.ch == Cell::TAIL) {
            after.ch = ' ';
        }
        row.put(x, Cell { ch: c, marks: ['\0'; 2], style });
        if w == 2 {
            row.put(x + 1, Cell { ch: Cell::TAIL, marks: ['\0'; 2], style });
        }
        g.x += w;
    }

    fn tab(&mut self) {
        let cols = self.cols;
        let style = self.style;
        let g = self.grid_mut();
        let to = ((g.x / 8 + 1) * 8).min(cols - 1).max(g.x);
        let y = g.y;
        let from = g.x;
        let row = g.at(y);
        // Going over what is there does not change it.
        for x in row.cells.len().max(from)..to {
            row.put(x, Cell::blank(style));
        }
        g.x = to;
    }

    /// One row down, which scrolls at the end.
    fn down(&mut self) {
        let (lines, full) = (self.lines, self.other.is_some());
        let g = self.grid_mut();
        let (from, to) = g.part.unwrap_or((0, lines));
        if g.y + 1 == to {
            if g.part.is_none() && !full {
                g.top += 1;
                let y = g.y;
                g.at(y);
                self.drop_old();
            } else {
                self.scroll_up(from, to, 1);
            }
        } else if g.y + 1 < lines {
            g.y += 1;
            let y = g.y;
            g.at(y);
        }
        let g = self.grid_mut();
        let y = g.y;
        let row = g.at(y);
        row.joined &= !row.cells.is_empty();
    }

    /// Takes rows away at `from` and adds empty ones before `to`.
    fn scroll_up(&mut self, from: usize, to: usize, n: usize) {
        let g = self.grid_mut();
        g.at(to.saturating_sub(1));
        for _ in 0..n.min(to.saturating_sub(from)) {
            g.rows.remove(g.top + from);
            g.rows.insert(g.top + to - 1, Row::new());
        }
    }

    fn scroll_down(&mut self, from: usize, to: usize, n: usize) {
        let g = self.grid_mut();
        g.at(to.saturating_sub(1));
        for _ in 0..n.min(to.saturating_sub(from)) {
            g.rows.remove(g.top + to - 1);
            g.rows.insert(g.top + from, Row::new());
        }
    }

    /// Takes what a program wrote.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.version += 1;
        let joined;
        let mut rest = if self.part.is_empty() {
            bytes
        } else {
            joined = [std::mem::take(&mut self.part).as_slice(), bytes].concat();
            &joined
        };
        while !rest.is_empty() {
            match std::str::from_utf8(rest) {
                Ok(s) => {
                    s.chars().for_each(|c| self.take(c));
                    break;
                }
                Err(e) => {
                    let (good, bad) = rest.split_at(e.valid_up_to());
                    std::str::from_utf8(good).unwrap_or_default().chars().for_each(|c| self.take(c));
                    let Some(n) = e.error_len() else {
                        // The rest of the sign comes with the next bytes.
                        self.part = bad.to_vec();
                        break;
                    };
                    self.take(char::REPLACEMENT_CHARACTER);
                    rest = &bad[n..];
                }
            }
        }
    }

    fn take(&mut self, c: char) {
        match std::mem::take(&mut self.read) {
            Read::Text => self.plain(c),
            Read::Escape => self.escape(c),
            Read::Code(args, mark) => self.code(c, args, mark),
            Read::Told(escaped) => match c {
                '\x07' | '\u{9c}' => {}
                '\\' if escaped => {}
                c => self.read = Read::Told(c == '\x1b'),
            },
            Read::Skip => {}
        }
    }

    fn plain(&mut self, c: char) {
        match c {
            '\n' | '\x0b' | '\x0c' => self.down(),
            '\r' => self.grid_mut().x = 0,
            '\t' => self.tab(),
            '\x08' => {
                let (cols, g) = (self.cols, self.grid_mut());
                g.x = g.x.min(cols).saturating_sub(1);
            }
            '\x1b' => self.read = Read::Escape,
            '\u{9b}' => self.read = Read::Code(Vec::new(), 0),
            c if c.is_control() => {}
            c => self.put(c),
        }
    }

    fn escape(&mut self, c: char) {
        match c {
            '[' => self.read = Read::Code(Vec::new(), 0),
            ']' | 'P' | 'X' | '^' | '_' => self.read = Read::Told(false),
            '(' | ')' | '*' | '+' | '#' | '%' | ' ' => self.read = Read::Skip,
            '7' => self.save(),
            '8' => self.restore(),
            'D' => self.down(),
            'E' => {
                self.grid_mut().x = 0;
                self.down();
            }
            'M' => {
                let lines = self.lines;
                let g = self.grid_mut();
                let (from, to) = g.part.unwrap_or((0, lines));
                if g.y == from {
                    self.scroll_down(from, to, 1);
                } else {
                    g.y = g.y.saturating_sub(1);
                }
            }
            'c' => {
                self.style = Style::default();
                self.erase_all();
                (self.grid_mut().x, self.grid_mut().y) = (0, 0);
            }
            '\x1b' => self.read = Read::Escape,
            _ => {}
        }
    }

    fn save(&mut self) {
        let style = self.style;
        let g = self.grid_mut();
        g.saved = (g.y, g.x, style);
    }

    fn restore(&mut self) {
        let (lines, cols) = (self.lines, self.cols);
        let g = self.grid_mut();
        let (y, x, style) = g.saved;
        (g.y, g.x) = (y.min(lines - 1), x.min(cols));
        self.style = style;
    }

    fn code(&mut self, c: char, mut args: Vec<u16>, mark: u8) {
        match c {
            '0'..='9' => {
                if args.is_empty() {
                    args.push(0);
                }
                if let Some(n) = args.last_mut() {
                    *n = n.saturating_mul(10).saturating_add(c as u16 - '0' as u16);
                }
                self.read = Read::Code(args, mark);
            }
            ';' | ':' => {
                if args.is_empty() {
                    args.push(0);
                }
                if args.len() < MAX_ARGS {
                    args.push(0);
                }
                self.read = Read::Code(args, mark);
            }
            '<'..='?' | ' '..='/' => self.read = Read::Code(args, c as u8),
            '@'..='~' => self.finish(c, &args, mark),
            // Control signs work in the middle of a code as well.
            '\x1b' => self.read = Read::Escape,
            c if c.is_control() => {
                self.plain(c);
                if matches!(self.read, Read::Text) {
                    self.read = Read::Code(args, mark);
                }
            }
            _ => {}
        }
    }

    fn finish(&mut self, c: char, args: &[u16], mark: u8) {
        let arg = |i: usize| args.get(i).copied().unwrap_or(0) as usize;
        let n = arg(0).max(1);
        let (lines, cols) = (self.lines, self.cols);
        match (mark, c) {
            (b'?', 'h' | 'l') => args.iter().for_each(|a| self.mode(*a, c == 'h')),
            (0, 'm') => self.paint(args),
            (0, 'J') => self.erase_screen(arg(0)),
            (0, 'K') => self.erase_line(arg(0)),
            (0, 's') => self.save(),
            (0, 'u') => self.restore(),
            (0, 'r') => {
                let (from, to) = (arg(0).max(1) - 1, if arg(1) == 0 { lines } else { arg(1).min(lines) });
                let g = self.grid_mut();
                g.part = (from + 1 < to && (from, to) != (0, lines)).then_some((from, to));
                (g.x, g.y) = (0, 0);
            }
            (0, 'S' | 'T' | 'L' | 'M') => {
                let g = self.grid();
                let (mut from, to) = g.part.unwrap_or((0, lines));
                if matches!(c, 'L' | 'M') {
                    if !(from..to).contains(&g.y) {
                        return;
                    }
                    from = g.y;
                }
                if matches!(c, 'S' | 'M') { self.scroll_up(from, to, n) } else { self.scroll_down(from, to, n) }
            }
            (0, '@' | 'P' | 'X') => {
                let blank = Cell::blank(self.style);
                let g = self.grid_mut();
                let (x, y) = (g.x, g.y);
                let cells = &mut g.at(y).cells;
                match c {
                    'X' => cells.iter_mut().skip(x).take(n).for_each(|c| *c = blank),
                    'P' if x < cells.len() => _ = cells.drain(x..(x + n).min(cells.len())),
                    '@' if x < cells.len() => {
                        cells.splice(x..x, std::iter::repeat_n(blank, n.min(cols)));
                        cells.truncate(cols);
                    }
                    _ => {}
                }
            }
            (0, _) => {
                let g = self.grid_mut();
                let x = g.x.min(cols - 1);
                match c {
                    'A' => g.y = g.y.saturating_sub(n),
                    'B' | 'e' => g.y = (g.y + n).min(lines - 1),
                    'C' | 'a' => g.x = (x + n).min(cols - 1),
                    'D' => g.x = x.saturating_sub(n),
                    'E' => (g.x, g.y) = (0, (g.y + n).min(lines - 1)),
                    'F' => (g.x, g.y) = (0, g.y.saturating_sub(n)),
                    'G' | '`' => g.x = (n - 1).min(cols - 1),
                    'd' => g.y = (n - 1).min(lines - 1),
                    'H' | 'f' => (g.y, g.x) = ((n - 1).min(lines - 1), (arg(1).max(1) - 1).min(cols - 1)),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn mode(&mut self, which: u16, on: bool) {
        match which {
            1 => self.arrows = on,
            25 => self.caret_shown = on,
            47 | 1047 | 1049 if on != self.other.is_some() => {
                self.other = on.then(Grid::new);
                self.epoch += 1;
                if !on {
                    self.style = Style::default();
                }
            }
            _ => {}
        }
    }

    fn erase_line(&mut self, how: usize) {
        let blank = Cell::blank(self.style);
        let cols = self.cols;
        let g = self.grid_mut();
        let (x, y) = (g.x, g.y);
        let cells = &mut g.at(y).cells;
        match how {
            0 => cells.truncate(x),
            1 => cells.iter_mut().take(x + 1).for_each(|c| *c = blank),
            _ => cells.clear(),
        }
        // A colored ground goes on to the edge.
        if blank != Cell::BLANK && how != 1 {
            cells.resize(cols, blank);
        }
    }

    fn erase_screen(&mut self, how: usize) {
        let lines = self.lines;
        match how {
            0 => {
                self.erase_line(0);
                let g = self.grid_mut();
                g.rows.truncate(g.top + g.y + 1);
            }
            1 => {
                self.erase_line(1);
                let g = self.grid_mut();
                let (top, y) = (g.top, g.y);
                g.rows.range_mut(top..top + y).for_each(|r| *r = Row::new());
            }
            3 => {
                if self.other.is_none() {
                    let much = self.main.top;
                    self.main.rows.drain(..much.min(self.main.rows.len()));
                    self.main.top = 0;
                    self.gone += much as u64;
                }
            }
            _ => {
                let y = self.grid().y;
                self.erase_all();
                let g = self.grid_mut();
                g.y = y.min(lines - 1);
                g.at(y);
            }
        }
    }

    /// An empty screen. What was there can still be scrolled to.
    fn erase_all(&mut self) {
        if let Some(g) = &mut self.other {
            g.rows.clear();
            return;
        }
        let used = self.main.rows.iter().rposition(|r| !r.cells.is_empty() || !matches!(r.kind, Kind::Text)).map_or(0, |i| i + 1);
        self.main.rows.truncate(used.max(self.main.top));
        self.main.top = self.main.rows.len();
        self.drop_old();
    }

    fn paint(&mut self, args: &[u16]) {
        let s = &mut self.style;
        if args.is_empty() {
            *s = Style::default();
        }
        let mut i = 0;
        while let Some(&a) = args.get(i) {
            i += 1;
            match a {
                0 => *s = Style::default(),
                1 => s.bits |= bits::BOLD,
                2 => s.bits |= bits::DIM,
                3 => s.bits |= bits::ITALIC,
                4 => s.bits |= bits::UNDERLINE,
                7 => s.bits |= bits::REVERSE,
                8 => s.bits |= bits::HIDDEN,
                9 => s.bits |= bits::STRIKE,
                21 | 22 => s.bits &= !(bits::BOLD | bits::DIM),
                23 => s.bits &= !bits::ITALIC,
                24 => s.bits &= !bits::UNDERLINE,
                27 => s.bits &= !bits::REVERSE,
                28 => s.bits &= !bits::HIDDEN,
                29 => s.bits &= !bits::STRIKE,
                30..=37 => s.ink = Ink::Index(a as u8 - 30),
                39 => s.ink = Ink::Usual,
                40..=47 => s.ground = Ink::Index(a as u8 - 40),
                49 => s.ground = Ink::Usual,
                90..=97 => s.ink = Ink::Index(a as u8 - 82),
                100..=107 => s.ground = Ink::Index(a as u8 - 92),
                38 | 48 => {
                    let part = |k: usize| args.get(i + k).map_or(0, |v| (*v).min(255) as u8);
                    let (ink, used) = match args.get(i) {
                        Some(5) => (Ink::Index(part(1)), 2),
                        Some(2) => (Ink::Rgb(part(1), part(2), part(3)), 4),
                        _ => return,
                    };
                    i += used;
                    *(if a == 38 { &mut s.ink } else { &mut s.ground }) = ink;
                }
                _ => {}
            }
        }
    }

    // ---- Reading ----

    /// The text between two places, as it goes to the clipboard.
    pub fn text(&self, from: Place, to: Place) -> String {
        let (from, to) = if from <= to { (from, to) } else { (to, from) };
        let first = self.first();
        let mut out = String::new();
        let mut some = false;
        for (i, row) in self.grid().rows.iter().enumerate() {
            let n = first + i as u64;
            if n < from.0 || n > to.0 || matches!(row.kind, Kind::Band(_) | Kind::Foot) {
                continue;
            }
            let a = if n == from.0 { from.1 } else { 0 }.max(row.lead()).min(row.cells.len());
            let b = if n == to.0 { to.1 } else { usize::MAX }.min(row.cells.len()).max(a);
            if some && !row.joined {
                out.truncate(out.trim_end_matches(' ').len());
                out.push('\n');
            }
            some = true;
            row.cells[a..b].iter().for_each(|c| c.push_to(&mut out));
        }
        out.truncate(out.trim_end_matches(' ').len());
        out
    }

    /// Where a text is found, without regard to capital letters.
    pub fn find(&self, what: &str, limit: usize) -> Vec<(Place, Place)> {
        let what: Vec<char> = what.chars().flat_map(char::to_lowercase).collect();
        let mut found = Vec::new();
        if what.is_empty() {
            return found;
        }
        let rows = &self.grid().rows;
        let mut i = 0;
        while i < rows.len() {
            // A line may go over several rows.
            let end = (i + 1..rows.len()).find(|k| !rows[*k].joined).unwrap_or(rows.len());
            let mut line: Vec<(char, Place)> = Vec::new();
            for k in i..end {
                let n = self.first() + k as u64;
                for (x, c) in rows[k].cells.iter().enumerate().skip(rows[k].lead()).filter(|(_, c)| c.ch != Cell::TAIL) {
                    line.extend(std::iter::once(c.ch).chain(c.marks).filter(|c| *c != '\0').flat_map(char::to_lowercase).map(|c| (c, (n, x))));
                }
            }
            let mut at = 0;
            while at + what.len() <= line.len() {
                if line[at..].iter().zip(&what).all(|(a, b)| a.0 == *b) {
                    let last = line[at + what.len() - 1].1;
                    found.push((line[at].1, (last.0, last.1 + 1)));
                    if found.len() >= limit {
                        return found;
                    }
                    at += what.len();
                } else {
                    at += 1;
                }
            }
            i = end;
        }
        found
    }

    /// The word around a place, or the whole line of it.
    pub fn around(&self, at: Place, line: bool) -> (Place, Place) {
        let rows = &self.grid().rows;
        let i = at.0.saturating_sub(self.first()) as usize;
        let Some(row) = rows.get(i) else { return (at, at) };
        if line {
            let mut a = i;
            while a > 0 && rows[a].joined {
                a -= 1;
            }
            let mut b = i;
            while rows.get(b + 1).is_some_and(|r| r.joined) {
                b += 1;
            }
            return ((self.first() + a as u64, 0), (self.first() + b as u64, rows[b].cells.len()));
        }
        // Paths and addresses are one word.
        let is_word = |c: &Cell| c.ch == Cell::TAIL || c.ch.is_alphanumeric() || "_-./~:@%+?=&#".contains(c.ch);
        if !row.cells.get(at.1).is_some_and(is_word) {
            return (at, (at.0, (at.1 + 1).min(row.cells.len()).max(at.1)));
        }
        let a = row.cells[..at.1].iter().rposition(|c| !is_word(c)).map_or(0, |x| x + 1);
        let b = row.cells[at.1..].iter().position(|c| !is_word(c)).map_or(row.cells.len(), |x| at.1 + x);
        ((at.0, a), (at.0, b))
    }

    /// The place after everything.
    pub fn end(&self) -> Place {
        let rows = &self.grid().rows;
        (self.first() + rows.len().saturating_sub(1) as u64, rows.back().map_or(0, |r| r.cells.len()))
    }
}

/// Breaks long lines anew for another width.
fn join_again<B>(g: &mut Grid<B>, cols: usize) {
    let caret = g.top + g.y;
    let mut rows: VecDeque<Row<B>> = VecDeque::with_capacity(g.rows.len());
    let mut found = false;
    let mut all = std::mem::take(&mut g.rows).into_iter().enumerate().peekable();
    while let Some((i, mut row)) = all.next() {
        // How many cells of this line are before the caret, if it is in here.
        let mut before = (i == caret).then_some(g.x);
        while let Some((k, more)) = all.next_if(|(_, r)| r.joined) {
            if k == caret {
                before = Some(row.cells.len() + g.x);
            }
            row.cells.extend(more.cells);
        }
        let mut cells = std::mem::take(&mut row.cells);
        let mut start = 0;
        loop {
            let mut end = cells.len().min(cols);
            if end < cells.len() && cells[end].ch == Cell::TAIL {
                end -= 1;
            }
            let rest = cells.split_off(end);
            row.cells = cells;
            rows.push_back(row);
            if let Some(x) = before.filter(|x| *x >= start && (rest.is_empty() || *x < start + end)) {
                (g.y, g.x, found) = (rows.len() - 1, (x - start).min(cols), true);
            }
            if rest.is_empty() {
                break;
            }
            start += end;
            cells = rest;
            row = Row { joined: true, ..Row::new() };
        }
    }
    if !found {
        // The caret is below the last row.
        (g.y, g.x) = (rows.len(), 0);
    }
    g.top = 0;
    g.rows = rows;
}

#[cfg(test)]
mod tests {
    use super::*;

    type S = Screen<u8>;

    fn lines(s: &S) -> Vec<String> {
        (0..s.len())
            .map(|i| {
                let mut t = String::new();
                s.row(i).unwrap().cells.iter().for_each(|c| c.push_to(&mut t));
                t.trim_end().to_owned()
            })
            .collect()
    }

    fn fed(cols: usize, rows: usize, text: &str) -> S {
        let mut s = S::new(cols, rows);
        s.feed(text.as_bytes());
        s
    }

    #[test]
    fn text_goes_over_the_edge() {
        let s = fed(5, 3, "abcdefg\r\nx");
        assert_eq!(lines(&s), ["abcde", "fg", "x"]);
        assert!(s.row(1).unwrap().joined && !s.row(2).unwrap().joined);
        assert_eq!(s.caret(), (2, 1));
        assert_eq!(lines(&fed(5, 3, "abcde\r\nx")), ["abcde", "x"], "a full row alone does not begin another one");
    }

    #[test]
    fn rows_scroll_out_at_the_top() {
        let s = fed(10, 2, "1\r\n2\r\n3\r\n4");
        assert_eq!(lines(&s), ["1", "2", "3", "4"]);
        assert_eq!((s.top(), s.caret()), (2, (3, 1)));
        let mut s = S::new(10, 2);
        for i in 0..MAX_ROWS + 50 {
            s.feed(format!("{i}\r\n").as_bytes());
        }
        assert_eq!(s.len(), MAX_ROWS);
        assert_eq!(s.first(), 51);
        assert_eq!(lines(&s)[0], "51");
    }

    #[test]
    fn colors_are_kept() {
        let s = fed(40, 2, "a\x1b[1;31mb\x1b[38;5;200mc\x1b[48;2;1;2;3md\x1b[0me\x1b[97;4mf\x1b[mg\x1b[38:5:9mh");
        let style = |x: usize| s.row(0).unwrap().cells[x].style;
        assert_eq!(style(0), Style::default());
        assert_eq!(style(1), Style { ink: Ink::Index(1), ground: Ink::Usual, bits: bits::BOLD });
        assert_eq!(style(2).ink, Ink::Index(200));
        assert_eq!(style(3).ground, Ink::Rgb(1, 2, 3));
        assert_eq!(style(4), Style::default());
        assert_eq!((style(5).ink, style(5).bits), (Ink::Index(15), bits::UNDERLINE));
        assert_eq!(style(6), Style::default());
        assert_eq!(style(7).ink, Ink::Index(9));
        assert_eq!(lines(&s), ["abcdefgh"]);
    }

    #[test]
    fn codes_may_arrive_in_pieces() {
        let mut s = S::new(20, 2);
        for b in "\x1b[31mสวัสดี\x1b[0m \x1b]0;title\x07x\x1b]2;t\x1b\\y".as_bytes() {
            s.feed(&[*b]);
        }
        assert_eq!(lines(&s), ["สวัสดี xy"]);
        s.feed(b"\xff\xc3(");
        assert_eq!(lines(&s), ["สวัสดี xy\u{fffd}\u{fffd}("]);
    }

    #[test]
    fn thai_marks_take_no_room() {
        let s = fed(20, 2, "ที่นี่x");
        assert_eq!(s.caret(), (0, 3));
        assert_eq!(s.row(0).unwrap().cells[0].marks, ['\u{e35}', '\u{e48}']);
        assert_eq!(columns("ที่นี่ น้ำ"), 5);
        assert_eq!(lines(&fed(3, 9, "\u{e48}a\u{e48}\u{e48}\u{e48}")), ["a\u{e48}\u{e48}"], "no more than two, and none alone");
    }

    #[test]
    fn wide_signs_take_two_places() {
        let s = fed(5, 3, "日本語x");
        assert_eq!(lines(&s), ["日本", "語x"]);
        assert_eq!(s.caret(), (1, 3));
        let s = fed(6, 3, "日本\x1b[2Gx");
        assert_eq!(lines(&s), [" x本"], "half of one is none");
        let s = fed(6, 3, "日本\x1b[1Gx");
        assert_eq!(lines(&s), ["x 本"]);
    }

    #[test]
    fn the_caret_goes_where_it_is_sent() {
        let s = fed(10, 4, "abc\x1b[3;2Hx\x1b[Ay\x1b[2Dz\x1b[99;99Hq");
        assert_eq!(lines(&s), ["abc", " zy", " x", "         q"]);
        assert_eq!(lines(&fed(10, 4, "one\rtwo\x08\x08\x08\x08X")), ["Xwo"]);
        assert_eq!(lines(&fed(20, 4, "a\tb\tc")), ["a       b       c"]);
    }

    #[test]
    fn parts_are_erased() {
        assert_eq!(lines(&fed(10, 3, "abcdef\x1b[3D\x1b[K")), ["abc"]);
        assert_eq!(lines(&fed(10, 3, "abcdef\x1b[3D\x1b[1K")), ["    ef"]);
        assert_eq!(lines(&fed(10, 3, "ab\r\ncd\r\nef\x1b[2;2H\x1b[J")), ["ab", "c"]);
        assert_eq!(lines(&fed(10, 3, "abcdef\x1b[2G\x1b[2P")), ["adef"]);
        assert_eq!(lines(&fed(10, 3, "abcdef\x1b[2G\x1b[2@")), ["a  bcdef"]);
        assert_eq!(lines(&fed(10, 3, "abcdef\x1b[2G\x1b[2X")), ["a  def"]);
    }

    #[test]
    fn an_emptied_screen_can_still_be_scrolled_to() {
        let s = fed(10, 2, "old\x1b[H\x1b[2Jnew");
        assert_eq!(lines(&s), ["old", "new"]);
        assert_eq!(s.top(), 1);
        assert_eq!(lines(&fed(10, 2, "1\r\n2\r\n3\x1b[3J")), ["2", "3"]);
    }

    #[test]
    fn a_part_of_the_screen_scrolls() {
        let s = fed(10, 4, "1\r\n2\r\n3\r\n4\x1b[2;3r\x1b[3;1H\nx");
        assert_eq!(lines(&s), ["1", "3", "x", "4"]);
        let s = fed(10, 4, "1\r\n2\r\n3\r\n4\x1b[2;3r\x1b[2;1H\x1bMx");
        assert_eq!(lines(&s), ["1", "x", "2", "4"]);
        assert_eq!(lines(&fed(10, 4, "1\r\n2\r\n3\r\n4\x1b[2H\x1b[L")), ["1", "", "2", "3"]);
        assert_eq!(lines(&fed(10, 4, "1\r\n2\r\n3\r\n4\x1b[2H\x1b[M")), ["1", "3", "4", ""]);
    }

    #[test]
    fn a_program_that_fills_the_window_leaves_no_trace() {
        let mut s = fed(10, 3, "before\r\n\x1b[?1049h\x1b[2J\x1b[H1\r\n2\r\n3\r\n4\x1b[?25l");
        assert!(s.is_full() && !s.caret_shown);
        assert_eq!(lines(&s), ["2", "3", "4"]);
        s.feed(b"\x1b[?1049l\x1b[?25h");
        assert_eq!(lines(&s), ["before", ""]);
        s.feed(b"\x1b[?1049h stays");
        s.settle();
        assert_eq!(lines(&s), ["before"], "even if it was killed");
        assert!(s.caret_shown);
    }

    #[test]
    fn prompts_are_rows() {
        let mut s = S::new(12, 6);
        s.command(1, "me >> ", "echo hello");
        s.feed(b"hello\r\nno end");
        s.settle();
        s.command(2, "me >> ", "x");
        s.settle();
        assert_eq!(lines(&s), ["", "", "me >> echo h", "ello", "hello", "no end", "", "", "me >> x"]);
        assert_eq!(s.row(0).unwrap().kind, Kind::Band(Box::new(1)));
        assert_eq!(s.row(6).unwrap().kind, Kind::Band(Box::new(2)));
        assert_eq!((s.row(2).unwrap().lead(), s.row(3).unwrap().lead()), (6, 0));
        assert_eq!(s.text((0, 0), s.end()), "echo hello\nhello\nno end\nx", "without the signs of the prompt");
    }

    #[test]
    fn another_width_breaks_lines_anew() {
        let mut s = fed(10, 4, "abcdefghijklmno\r\nxy\r\nlast");
        s.set_size(6, 4);
        assert_eq!(lines(&s), ["abcdef", "ghijkl", "mno", "xy", "last"]);
        assert_eq!(s.caret(), (4, 4));
        s.set_size(20, 4);
        assert_eq!(lines(&s), ["abcdefghijklmno", "xy", "last"]);
        assert_eq!(s.caret(), (2, 4));
        s.feed(b"!");
        assert_eq!(lines(&s)[2], "last!");
        let mut s = fed(6, 4, "日本語日本");
        s.set_size(5, 4);
        assert_eq!(lines(&s), ["日本", "語日", "本"]);
        let mut s = fed(10, 3, "abcdefghijkl");
        s.set_size(4, 3);
        assert_eq!((lines(&s).len(), s.caret()), (3, (2, 4)));
    }

    #[test]
    fn text_is_copied_without_the_edges() {
        let s = fed(5, 9, "abcdefg   \r\n  x  \r\nend");
        assert_eq!(s.text((0, 0), s.end()), "abcdefg\n  x\nend");
        assert_eq!(s.text((3, 2), (0, 3)), "defg\n  x\nen", "in any order");
        assert_eq!(s.text((0, 3), (1, 1)), "def");
    }

    #[test]
    fn words_and_lines_are_found() {
        let s = fed(10, 9, "cat /home/a.txt, b\r\nx");
        assert_eq!(s.text(s.around((0, 5), false).0, s.around((0, 5), false).1), "/home/");
        assert_eq!(s.around((0, 3), false), ((0, 3), (0, 4)));
        assert_eq!(s.around((1, 2), true), ((0, 0), (1, 8)));
        assert_eq!(s.around((9, 9), true), ((9, 9), (9, 9)));
        assert_eq!(s.find("HOME/A", 9), [((0, 5), (1, 1))], "over the edge as well");
        assert_eq!(s.find("a", 2).len(), 2);
        assert_eq!(s.find("", 9), []);
        assert_eq!(fed(20, 2, "ที่นี่").find("ที่", 9), [((0, 0), (0, 1))]);
    }

    #[test]
    fn anything_is_survived() {
        let signs: Vec<&str> =
            "\x1b[ \x1b] \x1b \x07 \r \n \t \x08 ; ? 1 2 9 99999 0 H J K m r L M P @ X S T A B C D s u h l 1049h 7 8 c E d G a 日 ก ่ \u{200d} : ("
                .split(' ')
                .collect();
        let mut seed = 3u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 14) as usize
        };
        for _ in 0..300 {
            let mut s = S::new(next() % 12, next() % 6);
            for _ in 0..200 {
                let t: String = (0..next() % 12).map(|_| signs[next() % signs.len()]).collect();
                s.feed(t.as_bytes());
                match next() % 23 {
                    0 => s.set_size(next() % 14, next() % 7),
                    1 => s.settle(),
                    2 => s.command(0, "> ", &t),
                    3 => s.clear(),
                    4 => _ = s.find(&t, 5),
                    5 => _ = s.text((next() as u64 % 40, next() % 9), (next() as u64 % 40, next() % 9)),
                    6 => _ = s.around((next() as u64 % 40, next() % 9), next() % 2 == 0),
                    _ => {}
                }
                let (cols, _) = s.size();
                assert!((0..s.len()).all(|i| s.row(i).unwrap().cells.len() <= cols));
                assert!(s.caret().1 <= cols);
            }
        }
    }
}
