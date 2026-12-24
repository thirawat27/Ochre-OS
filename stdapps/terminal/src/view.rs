//! Draws cells, marks and the caret.

use alovira::prelude::*;

use crate::complete::Choices;
use crate::prompt::Size;
use crate::screen::{Cell, Ink, Row, Style, bits, columns};

/// Rows of the list for completing.
const MOST_ROWS: usize = 6;

/// Where rows and columns are in the window.
#[derive(Clone, Copy)]
pub struct Rows {
    pub left: f32,
    pub top: f32,
    pub cell: Vec2,
}

impl Rows {
    pub fn y(&self, row: usize) -> f32 {
        self.top + row as f32 * self.cell.y
    }
}

/// The sixteen named colors, on a dark and on a light ground.
pub const DARK: [u32; 16] = [
    0x4a4f5a, 0xf0616d, 0x6fcf7c, 0xe5b454, 0x5ea8f2, 0xc98bf0, 0x4fc4cf, 0xc9ced8, 0x7d8493, 0xff7b85, 0x7ee8a5, 0xf7cd6e, 0x7cc0ff, 0xdca6ff, 0x6fe0ea,
    0xffffff,
];
const LIGHT: [u32; 16] = [
    0x1f232b, 0xc22f3d, 0x1e7d34, 0x8d6200, 0x1d62b8, 0x8a3fb8, 0x0b7580, 0x5f6673, 0x6d7482, 0xc4283a, 0x177a3c, 0x8a5c00, 0x1a5fc0, 0x7d35b0, 0x07707c,
    0x14171c,
];

/// One of the 256 colors of terminals.
pub fn indexed(i: u8, dark: bool) -> u32 {
    match i {
        0..16 => (if dark { DARK } else { LIGHT })[i as usize],
        16..232 => {
            let part = |n: u8| if n == 0 { 0 } else { 55 + 40 * u32::from(n) };
            let i = i - 16;
            part(i / 36) << 16 | part(i / 6 % 6) << 8 | part(i % 6)
        }
        _ => (8 + 10 * u32::from(i - 232)) * 0x01_0101,
    }
}

fn color(ink: Ink, usual: Color, dark: bool) -> Color {
    match ink {
        Ink::Usual => usual,
        Ink::Index(i) => Color::hex(indexed(i, dark)),
        Ink::Rgb(r, g, b) => Color::hex(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)),
    }
}

/// Text and ground of a style; no ground is the one of the window.
fn colors(s: Style, ui: &Ui) -> (Color, Option<Color>) {
    // On a ground of its own the colors are the usual ones of terminals.
    let dark = ui.ctx.theme.dark || s.ground != Ink::Usual;
    let usual = ui.surface.text();
    let window = Color::hex(if ui.ctx.theme.dark { 0x17191e } else { 0xfafafa });
    // Bold is a brighter color as well, as programs expect.
    let ink = match s.ink {
        Ink::Index(i @ 0..8) if s.bits & bits::BOLD != 0 => Ink::Index(i + 8),
        i => i,
    };
    let (mut fore, mut back) = (color(ink, usual, dark), (s.ground != Ink::Usual).then(|| color(s.ground, window, dark)));
    if s.bits & bits::REVERSE != 0 {
        (fore, back) = (back.unwrap_or(window), Some(fore));
    }
    if s.bits & bits::DIM != 0 {
        fore = fore.alpha(0.62);
    }
    if s.bits & bits::HIDDEN != 0 {
        fore = Color::TRANSPARENT;
    }
    (fore, back)
}

/// The part of its cell that a block element fills: left, top, right and bottom, from 0 to 1.
pub fn block(c: char) -> Option<[f32; 4]> {
    let c = c as u32;
    Some(match c {
        0x2580 => [0.0, 0.0, 1.0, 0.5],
        0x2581..=0x2588 => [0.0, 1.0 - (c - 0x2580) as f32 / 8.0, 1.0, 1.0],
        0x2589..=0x258f => [0.0, 0.0, (0x2590 - c) as f32 / 8.0, 1.0],
        0x2590 => [0.5, 0.0, 1.0, 1.0],
        _ => return None,
    })
}

/// Whether the monospaced font has it, so that many of them can be drawn as one text.
fn is_even(c: &Cell) -> bool {
    c.marks[0] == '\0' && block(c.ch).is_none() && matches!(c.ch as u32, 0x20..0x7f | 0xa0..0x300 | 0x370..0x483 | 0x2010..0x2028 | 0x2500..0x25a0)
}

/// Draws a row from a column on.
pub fn draw_cells<B>(ui: &mut Ui, at: Vec2, row: &Row<B>, from: usize, size: Size) {
    let cells = &row.cells;
    let mut x = from;
    let mut text = String::new();
    while x < cells.len() {
        let c = cells[x];
        text.clear();
        c.push_to(&mut text);
        let mut end = x + 1;
        if is_even(&c) {
            while end < cells.len() && cells[end].style == c.style && is_even(&cells[end]) {
                cells[end].push_to(&mut text);
                end += 1;
            }
        } else {
            while end < cells.len() && cells[end].ch == Cell::TAIL {
                end += 1;
            }
        }
        draw_run(ui, vec2(at.x + x as f32 * size.cell.x, at.y), &text, end - x, c.style, is_even(&c), size);
        x = end;
    }
}

fn draw_run(ui: &mut Ui, at: Vec2, text: &str, count: usize, s: Style, even: bool, size: Size) {
    let (ink, ground) = colors(s, ui);
    let (wide, high) = (count as f32 * size.cell.x, size.cell.y);
    // Both edges on whole pixels, so that nothing shines through between two cells.
    let scale = ui.ctx.pixels_per_point();
    let whole = |v: f32| (v * scale).round() / scale;
    let filled = |left: f32, top: f32, right: f32, bottom: f32| {
        let (left, top) = (whole(at.x + left * wide), whole(at.y + top * high));
        rect(left, top, whole(at.x + right * wide) - left, whole(at.y + bottom * high) - top)
    };
    if let Some(g) = ground {
        ui.painter().fill(filled(0.0, 0.0, 1.0, 1.0), 0.0, g);
    }
    // The signs of a font do not reach the edges of the cell, and pictures of blocks would have gaps.
    if let Some([left, top, right, bottom]) = text.chars().next().and_then(block) {
        ui.painter().fill(filled(left, top, right, bottom), 0.0, ink);
    } else if !text.trim().is_empty() && ink.a > 0.0 {
        let mut style = TextStyle::new(size.text).monospace().max_lines(1);
        if s.bits & bits::BOLD != 0 {
            style = style.weight(Weight::Bold);
        }
        let l = if s.bits & bits::ITALIC != 0 {
            ui.layout_marked(text, &[Span::new(0..text.len(), Mark::ITALIC)], &style, None)
        } else {
            ui.layout_text(text, &style, None)
        };
        // Signs of other fonts are made to fit into their cells.
        let scale = if !even && l.size.x > wide { wide / l.size.x } else { 1.0 };
        let x = if even { at.x } else { at.x + 0.5 * (wide - l.size.x * scale) };
        ui.painter().text_scaled(vec2(x, at.y + 0.5 * (high - l.size.y * scale)), &l, ink, scale);
    }
    for (bit, y) in [(bits::UNDERLINE, 0.9), (bits::STRIKE, 0.52)] {
        if s.bits & bit != 0 {
            let y = (at.y + high * y).round();
            ui.painter().fill(rect(at.x, y, wide, (size.text / 13.0).round().max(1.0)), 0.0, ink);
        }
    }
}

/// A ground below some cells of a row.
pub fn draw_mark(ui: &mut Ui, place: Rows, row: usize, from: usize, to: usize, color: Color) {
    if to > from {
        let r = rect(place.left + from as f32 * place.cell.x, place.y(row), (to - from) as f32 * place.cell.x, place.cell.y);
        ui.painter().fill(r, Corners::Round(3.0), color);
    }
}

pub fn draw_caret(ui: &mut Ui, place: Rows, row: usize, col: usize, strong: bool) {
    let r = rect(place.left + col as f32 * place.cell.x, place.y(row) + 1.0, place.cell.x, place.cell.y - 2.0);
    let color = ui.ctx.theme.accent;
    if strong {
        ui.painter().fill(r, Corners::Round(2.0), color.alpha(0.6));
    } else {
        ui.painter().stroke(r.shrink(0.5), Corners::Round(2.0), 1.0, color.alpha(0.6));
    }
}

/// The list for completing, in columns: where each stands, and the chosen one.
pub type MenuRows = Vec<Vec<(usize, String, bool)>>;

/// Arranges the candidates in rows of equal columns.
pub fn menu_rows(c: &Choices, cols: usize) -> MenuRows {
    let wide = c.all.iter().map(|c| columns(&c.shown)).max().unwrap_or(1).min(cols.saturating_sub(2).max(1)) + 2;
    let across = (cols / wide).max(1);
    let count = c.all.len().div_ceil(across);
    // The rows around the chosen one.
    let from = c.at.map_or(0, |i| i / across).saturating_sub(MOST_ROWS - 1).min(count.saturating_sub(MOST_ROWS));
    let mut rows: MenuRows = c
        .all
        .chunks(across)
        .enumerate()
        .skip(from)
        .take(MOST_ROWS)
        .map(|(y, row)| row.iter().enumerate().map(|(x, one)| (x * wide, one.shown.clone(), c.at == Some(y * across + x))).collect())
        .collect();
    if count > MOST_ROWS {
        rows.push(vec![(0, format!("{} {}", c.all.len(), tr("possibilities")), false)]);
    }
    rows
}

pub fn draw_menu(ui: &mut Ui, rows: &MenuRows, place: Rows, first: usize, size: Size) {
    let style = TextStyle::new(size.text).monospace().max_lines(1);
    let (accent, usual) = (ui.ctx.theme.accent, ui.surface.secondary());
    for (y, row) in rows.iter().enumerate() {
        for (x, name, chosen) in row {
            let l = ui.layout_text(name, &style, None);
            let at = vec2(place.left + *x as f32 * size.cell.x, place.y(first + y));
            if *chosen {
                let r = rect(at.x - 4.0, at.y, l.size.x + 8.0, size.cell.y);
                ui.painter().fill(r, Corners::Round(4.0), accent.alpha(0.3));
            }
            let ink = if *chosen { ui.surface.text() } else { usual };
            ui.painter().text(vec2(at.x, at.y + 0.5 * (size.cell.y - l.size.y)), &l, ink);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::complete::Candidate;

    #[test]
    fn the_colors_of_terminals() {
        assert_eq!([16, 21, 196, 231, 232, 255].map(|i| indexed(i, true)), [0, 0x0000ff, 0xff0000, 0xffffff, 0x080808, 0xeeeeee]);
        assert_ne!(indexed(3, true), indexed(3, false));
    }

    #[test]
    fn candidates_stand_in_columns() {
        let all = |n: usize| (0..n).map(|i| Candidate { text: String::new(), shown: format!("n{i:03}") }).collect();
        let rows = menu_rows(&Choices { start: 0, all: all(5), at: Some(4) }, 20);
        assert_eq!(rows.iter().map(Vec::len).collect::<Vec<_>>(), [3, 2]);
        assert_eq!(rows[1][1], (6, "n004".into(), true));
        let rows = menu_rows(&Choices { start: 0, all: all(300), at: Some(299) }, 20);
        assert_eq!(rows.len(), MOST_ROWS + 1);
        assert!(rows[MOST_ROWS - 1].iter().any(|c| c.2), "the chosen one is seen");
        assert_eq!(menu_rows(&Choices { start: 0, all: all(2), at: None }, 2).len(), 2, "one below the other where it is narrow");
    }
}
