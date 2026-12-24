//! The values of a text as rows that open and close.

use std::sync::Arc;

use alovira::prelude::*;
use alovira::{Response, icons};
use notepad::buffer::Wanted;

use crate::parse::{Doc, Kind};

/// As many rows are open at first, if there are enough.
const FIRST_ROWS: usize = 40;
/// Letters of a value that are shown in its row.
const MOST_SHOWN: usize = 300;
const ROW: f32 = 30.0;
/// The titles above the rows, as high as the grid makes them.
const TITLES: f32 = 32.0;

pub struct Tree {
    pub doc: Arc<Doc>,
    /// Whether a value shows what lies in it.
    open: Vec<bool>,
    /// The values that can be seen.
    rows: Vec<usize>,
    pub chosen: Option<usize>,
    /// The chosen one has to come into view.
    reveal: bool,
}

/// A text in one line, with signs for what has no letter, and cut off where nobody sees it.
fn one_line(t: &str) -> String {
    let mut out = String::new();
    for c in t.chars().take(MOST_SHOWN) {
        if c.is_control() { out.extend(c.escape_debug()) } else { out.push(c) }
    }
    out
}

impl Tree {
    /// Opens the first values, level by level.
    pub fn new(doc: Doc) -> Self {
        let mut t = Self { open: vec![false; doc.len()], doc: Arc::new(doc), rows: Vec::new(), chosen: None, reveal: false };
        let (mut level, mut rows) = (vec![0], 1);
        while !level.is_empty() {
            let mut next = Vec::new();
            for i in level {
                let count = t.doc.node(i).count as usize;
                if i == 0 || rows + count <= FIRST_ROWS {
                    t.open[i] = true;
                    rows += count;
                    // Those that do not fit stay closed anyway.
                    next.extend(t.doc.inside(i).filter(|c| t.doc.node(*c).count > 0).take(FIRST_ROWS));
                }
            }
            level = next;
        }
        t.arrange();
        t
    }

    /// The same for a text that has changed: what was open and chosen stays so.
    pub fn renew(&mut self, doc: Doc) {
        let kept: Vec<usize> = self.rows.iter().copied().filter(|i| self.open[*i]).chain(self.chosen).collect();
        let to = doc.follow(&self.doc, &kept);
        self.chosen = self.chosen.and_then(|c| to.get(&c).copied());
        let mut open = vec![false; doc.len()];
        open[0] = true;
        for (old, new) in to {
            open[new] |= self.open[old];
        }
        (self.open, self.doc) = (open, Arc::new(doc));
        self.arrange();
    }

    fn arrange(&mut self) {
        self.rows.clear();
        let mut i = 0;
        while i < self.doc.len() {
            self.rows.push(i);
            i = if self.open[i] { i + 1 } else { self.doc.end(i) };
        }
    }

    pub fn turn(&mut self, i: usize) {
        self.open[i] = !self.open[i];
        self.arrange();
        // What was chosen in it goes out of sight.
        if let Some(c) = self.chosen.filter(|c| *c > i && *c < self.doc.end(i))
            && !self.rows.contains(&c)
        {
            self.chosen = Some(i);
        }
    }

    /// Opens or closes a value and everything in it.
    pub fn turn_all(&mut self, i: usize, open: bool) {
        self.open[i..self.doc.end(i)].fill(open);
        // Nobody wants to see one closed row and nothing else.
        self.open[0] = true;
        self.arrange();
        if let Some(c) = self.chosen {
            self.choose(self.doc.way(c).into_iter().find(|w| !self.open[*w]).unwrap_or(c));
        }
    }

    /// Chooses a value, and opens what it lies in.
    pub fn choose(&mut self, i: usize) {
        for w in self.doc.way(i) {
            self.open[w] |= w != i;
        }
        self.arrange();
        (self.chosen, self.reveal) = (Some(i), true);
    }

    /// What stands in a cell.
    fn text(&self, c: GridCell) -> String {
        let i = self.rows[c.row];
        let node = self.doc.node(i);
        match (c.column, node.kind) {
            (0, _) if i == 0 => tr("Whole text").into(),
            (0, _) => self.doc.name(i).map_or_else(|| self.doc.step(i), |n| one_line(&n)),
            (_, Kind::Object) => format!("{{ {} }}", node.count),
            (_, Kind::Array) => format!("[ {} ]", node.count),
            (_, Kind::Text) => format!("\"{}\"", one_line(&self.doc.value(i))),
            _ => one_line(self.doc.raw(i)),
        }
    }

    /// Shows the rows in the room that is left, but for some points at the bottom. Returns the
    /// value that was double clicked or that Enter was pressed on, unless it opened, and the
    /// response for the menu of the chosen one.
    pub fn show(&mut self, ui: &mut Ui, words: &Wanted, below: f32) -> (Option<usize>, Response) {
        let mut at = self.chosen.and_then(|c| self.rows.binary_search(&c).ok()).map(|row| GridCell { row, column: 0 });
        let height = (ui.available_height() - below).max(TITLES + ROW);
        if std::mem::take(&mut self.reveal)
            && let Some(c) = at
        {
            self.scroll_to(ui, c.row, height - TITLES);
        }
        let width = ui.available_width();
        let columns = [Column::new(tr("Name")).width((0.4 * width).clamp(130.0, 420.0)), Column::new(tr("Value")).fill()];
        let mut over = None;
        let event = DataGrid::new("values", &columns)
            .selected(&mut at)
            .row_height(ROW)
            .height(height)
            .nested(|row| {
                let i = self.rows[row];
                Nesting { depth: self.doc.way(i).len() - 1, open: (self.doc.node(i).count > 0).then_some(self.open[i]) }
            })
            .keys(|row| self.rows[row])
            .draw(|ui, c| {
                let place = ui.area();
                if ui.ctx.input.pointer.is_some_and(|p| ui.clip().contains(p) && p.y >= place.min.y && p.y < place.max.y) {
                    over = Some(c.row);
                }
                self.cell(ui, c, place, words);
                true
            })
            .show(ui, self.rows.len(), |c| self.text(c).into());
        self.chosen = at.map(|c| self.rows[c.row]);
        let mut entered = None;
        match event {
            Some(GridEvent::Turned(row)) => self.turn(self.rows[row]),
            Some(GridEvent::Opened(row)) => {
                let i = self.rows[row];
                if self.doc.node(i).count > 0 { self.turn(i) } else { entered = Some(i) }
            }
            _ => {}
        }
        // Clicks with the other button do not reach the rows, so they are looked for here.
        let mut menu = Response::idle(ui.id().with("menu of a value"), ui.area());
        menu.pointer = ui.ctx.input.pointer;
        if let Some(row) = over.filter(|_| ui.ctx.input.secondary_clicked && !ui.ctx.is_covered()) {
            self.chosen = Some(self.rows[row]);
            menu.secondary_clicked = true;
        }
        (entered, menu)
    }

    /// Brings a row into the middle, unless it is in view. The grid only follows its keys itself.
    fn scroll_to(&self, ui: &mut Ui, row: usize, view: f32) {
        // The place where the grid keeps how far it is scrolled.
        let id = ui.id().with(("grid", "values"));
        let area = ui.area();
        ui.at(id, area, |ui| {
            let scroll = Scroll::both().id("rows");
            let (at, top) = (scroll.offset(ui), row as f32 * ROW);
            if top < at.y || top + ROW > at.y + view {
                scroll.scroll_to(ui, vec2(at.x, (top - 0.4 * view).max(0.0)));
            }
        });
    }

    fn cell(&self, ui: &mut Ui, c: GridCell, place: Rect, words: &Wanted) {
        let node = self.doc.node(self.rows[c.row]);
        let (s, theme) = (ui.surface, &ui.ctx.theme);
        // On a light ground the colors have to be darker to be read, on a dark one lighter.
        let ink = |c: Color| c.lerp(if theme.dark { Color::WHITE } else { Color::BLACK }, 0.38);
        let ink = match (c.column, node.kind) {
            (0, _) if node.is_item() => s.secondary(),
            (0, _) => s.text(),
            (_, Kind::Object | Kind::Array) => s.secondary(),
            (_, Kind::Text) => ink(theme.success),
            (_, Kind::Number) => ink(theme.info),
            _ => ink(theme.warning),
        };
        let (marked, corners) = (theme.warning.alpha(0.38), Corners::Round(3.0));
        let mut x = place.min.x;
        if c.column == 0 {
            let icon = match node.kind {
                Kind::Object => icons::BRACES,
                Kind::Array => icons::BRACKETS,
                Kind::Text => icons::TEXT,
                Kind::Number => icons::HASH,
                Kind::True | Kind::False => icons::TOGGLE,
                Kind::Null => icons::CIRCLE_DASHED,
            };
            ui.painter().icon(vec2(x + 8.0, place.center().y), 16.0, icon, s.secondary());
            x += 24.0;
        }
        let text = self.text(c);
        let layout = ui.layout_text(&text, &ui.ctx.theme.body().max_lines(1), Some((place.max.x - x).max(8.0)));
        let origin = vec2(x, place.center().y - 0.5 * layout.size.y);
        // Numbers of items and of what lies in something are no text that can be found.
        let can_be_found = if c.column == 0 { !node.is_item() } else { !node.kind.holds_others() };
        if let Some(f) = words.find(&text, 0).filter(|_| can_be_found) {
            for r in layout.selection(f.start, f.end) {
                ui.painter().fill(r.translate(origin).intersect(place), corners, marked);
            }
        }
        ui.painter().text(origin, &layout, ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(t: &str) -> Tree {
        Tree::new(Doc::read(t.into()).unwrap())
    }

    fn shown(t: &Tree) -> Vec<String> {
        t.rows.iter().map(|i| t.doc.path(*i)).collect()
    }

    #[test]
    fn small_texts_are_open_and_large_ones_are_not() {
        assert_eq!(shown(&tree(r#"{"a":[1,{"b":2}]}"#)).len(), 5);
        let many = format!("[{}]", ["[1,2,3]"; 30].join(","));
        assert_eq!(shown(&tree(&many)).len(), 31 + 3 * 3);
        let one = tree("5");
        assert_eq!((one.rows.len(), one.text(GridCell { row: 0, column: 1 })), (1, "5".into()));
    }

    #[test]
    fn what_is_chosen_stays_in_sight() {
        let mut t = tree(r#"{"a":{"b":{"c":1}},"d":2}"#);
        t.choose(3);
        t.turn(1);
        assert_eq!((shown(&t), t.chosen), (vec!["$".into(), "$.a".into(), "$.d".into()], Some(1)));
        t.choose(3);
        assert_eq!(shown(&t).len(), 5);
        t.turn_all(0, false);
        assert_eq!((shown(&t).len(), t.chosen), (3, Some(1)));
        t.turn_all(0, true);
        assert_eq!((shown(&t).len(), t.chosen), (5, Some(1)));
    }

    #[test]
    fn a_change_of_the_text_keeps_what_is_open() {
        let mut t = tree(r#"{"a":[1],"b":[2]}"#);
        t.turn(1);
        t.choose(4);
        t.renew(Doc::read(r#"{"new":[0],"a":[1],"b":[2,3]}"#.into()).unwrap());
        assert_eq!(shown(&t), ["$", "$.new", "$.a", "$.b", "$.b[0]", "$.b[1]"]);
        assert_eq!(t.doc.path(t.chosen.unwrap()), "$.b[0]");
        t.renew(Doc::read("[]".into()).unwrap());
        assert_eq!((shown(&t), t.chosen), (vec!["$".to_owned()], None));
    }

    #[test]
    fn cells_have_one_line() {
        let t = tree(r#"{"a\nb":"x\ty\u0007ไทย"}"#);
        assert_eq!(t.text(GridCell { row: 1, column: 0 }), "a\\nb");
        assert_eq!(t.text(GridCell { row: 1, column: 1 }), "\"x\\ty\\u{7}ไทย\"");
    }
}
