//! The colors of the notes, and how a note looks on the board.

use std::sync::Arc;

use alovira::access::{AccessNode, Role};
use alovira::prelude::*;
use alovira::{Response, Surface, TextLayout, icons};
use notepad::words;

use crate::list::{COLORS, Note, parts};

/// Name, and the paper in a light and in a dark window.
const PAPERS: [(&str, u32, u32); COLORS] = [
    ("Yellow", 0xf9e7a2, 0x4d421f),
    ("Orange", 0xfad2ae, 0x523825),
    ("Pink", 0xf8c8d4, 0x512d39),
    ("Green", 0xcde7bb, 0x30472a),
    ("Blue", 0xc1def3, 0x264255),
    ("Violet", 0xdbcff4, 0x3e3558),
    ("Gray", 0xe3e2df, 0x3d3c3f),
];

/// Letters of a note that the board shows at most. More would not fit into its lines.
const SHOWN: usize = 480;
const LINES: usize = 9;
const PAD: f32 = 14.0;

pub fn name(color: usize) -> &'static str {
    tr(PAPERS[color].0)
}

pub fn color(ui: &Ui, color: usize) -> Color {
    let (_, light, dark) = PAPERS[color];
    Color::hex(light).lerp(Color::hex(dark), if ui.ctx.theme.dark { 1.0 } else { 0.0 })
}

/// The color of a whole sheet, and the one that a text field turns into it.
pub fn sheet(ui: &Ui, c: usize) -> (Color, Color) {
    let fill = surface(ui).fill();
    let paper = color(ui, c).lerp(fill.alpha(1.0), 0.5 * fill.a);
    let below = |all: f32, fill_part: f32| ((all - fill_part * fill.a) / (1.0 - fill.a)).clamp(0.0, 1.0);
    let below = Color::rgb(below(paper.r, fill.r), below(paper.g, fill.g), below(paper.b, fill.b));
    // What the field makes of it. A part that would have to be below nothing stays a little off.
    (below.lerp(fill.alpha(1.0), fill.a), below)
}

/// What lies on paper.
pub fn surface(ui: &Ui) -> Surface {
    Surface { contrast: ui.surface.contrast, ..Surface::glass(if ui.ctx.theme.dark { 1.0 } else { 0.0 }) }
}

/// The words of a note as the board shows them. Finding the places where Thai may wrap takes too
/// long to do it again for every frame.
pub struct Face {
    title: String,
    body: String,
}

impl Face {
    pub fn new(text: &str) -> Self {
        let (title, body) = parts(text);
        let short = |s: &str| words::spaced(&s.chars().take(SHOWN).collect::<String>()).into_owned();
        Self { title: short(title), body: short(body) }
    }
}

/// A face that is laid out for a width.
pub struct Card {
    title: Arc<TextLayout>,
    body: Option<Arc<TextLayout>>,
    date: Arc<TextLayout>,
    pub height: f32,
}

impl Card {
    pub fn new(ui: &mut Ui, face: &Face, date: &str, width: f32) -> Self {
        let body = ui.ctx.theme.body();
        let title = if face.title.is_empty() { tr("Empty note") } else { &face.title };
        // The pin has its place at the end of the first line.
        let title = ui.layout_text(title, &TextStyle { size: body.size + 1.0, ..body }.weight(Weight::Semibold).max_lines(3), Some(width - 2.0 * PAD - 22.0));
        let text = (!face.body.is_empty()).then(|| ui.layout_text(&face.body, &body.max_lines(LINES), Some(width - 2.0 * PAD)));
        let date = ui.layout_text(date, &ui.ctx.theme.caption().max_lines(1), Some(width - 2.0 * PAD));
        let height = PAD + title.size.y + text.as_ref().map_or(0.0, |t| 6.0 + t.size.y) + 10.0 + date.size.y + PAD - 2.0;
        Self { title, body: text, date, height: height.ceil() }
    }

    /// Shows it at a place. Returns what happened to it, and whether its pin was clicked.
    pub fn show(&self, ui: &mut Ui, r: Rect, n: &Note, open: bool) -> (Response, bool) {
        let id = ui.id().with(("note", n.id));
        let r = ui.interact(id, r, Sense::Press);
        ui.focusable(&r);
        if r.hovered {
            ui.ctx.set_cursor(Cursor::Hand);
        }
        let (paper, s, accent) = (color(ui, n.color), surface(ui), ui.ctx.theme.accent);
        let corners = Corners::Round(12.0);
        let lift = ui.ctx.animate(id.with("lift"), f32::from(r.hovered), Motion::new(0.25, 1.0));
        if lift > 0.01 {
            ui.painter().shadow(r.rect.translate(vec2(0.0, 3.0)), corners, 12.0, Color::BLACK.alpha(0.16 * lift));
        }
        ui.painter().fill(r.rect, corners, paper);
        if open {
            ui.painter().stroke(r.rect, corners, 2.0, accent);
        }
        let mut at = r.rect.min + vec2(PAD, PAD);
        ui.painter().text(at, &self.title, if parts(&n.text).0.is_empty() { s.tertiary() } else { s.text() });
        at.y += self.title.size.y + 6.0;
        if let Some(body) = &self.body {
            ui.painter().text(at, body, s.text().fade(0.82));
        }
        ui.painter().text(vec2(at.x, r.rect.max.y - PAD + 2.0 - self.date.size.y), &self.date, s.secondary());
        ui.focus_ring(id, r.rect.shrink(2.0), Corners::Round(10.0));
        ui.describe(|| AccessNode::new(id, Role::Button, r.rect, parts(&n.text).0).selected(open));

        let place = rect(r.rect.max.x - 36.0, r.rect.min.y + 6.0, 30.0, 30.0);
        let inside = ui.ctx.input.pointer.is_some_and(|p| r.rect.contains(p)) && !ui.ctx.is_covered();
        if !(n.pinned || inside || ui.ctx.shows_focus(id)) {
            return (r, false);
        }
        let label = tr(if n.pinned { "Unpin" } else { "Pin to the top" });
        let pin = ui.interact(id.with("pin"), place, Sense::Press).tooltip(ui, label);
        if pin.hovered {
            ui.painter().fill(place, Corners::Capsule, s.fill());
        }
        ui.painter().icon(place.center(), 16.0, icons::PIN, if n.pinned { s.text() } else { s.secondary() });
        ui.describe(|| AccessNode::new(id.with("pin"), Role::Button, place, label));
        (r, pin.clicked)
    }
}

/// A row of dots to choose a color with. Returns the one that was clicked.
pub fn dots(ui: &mut Ui, now: usize) -> Option<usize> {
    let mut chosen = None;
    // A menu is narrower than all of them side by side.
    let width = (ui.available_width() / COLORS as f32).floor().min(28.0);
    ui.row(|ui| {
        ui.spacing = 0.0;
        for c in 0..COLORS {
            let id = ui.name(("dot", c));
            let r = ui.allocate_response(id, vec2(width, 28.0), Sense::Press);
            ui.focusable(&r);
            let r = r.tooltip(ui, name(c));
            let dot = Rect::from_center_size(r.rect.center(), vec2(20.0, 20.0));
            let (paper, s) = (color(ui, c), ui.surface);
            ui.painter().fill(dot, Corners::Capsule, paper);
            let edge = if r.hovered || c == now { s.secondary() } else { s.tertiary() };
            ui.painter().stroke(dot, Corners::Capsule, if c == now { 1.6 } else { 1.0 }, edge);
            if c == now {
                let ink = surface(ui).text();
                ui.painter().icon(dot.center(), 12.0, icons::CHECK, ink);
            }
            ui.focus_ring(id, dot.expand(2.0), Corners::Capsule);
            ui.describe(|| AccessNode::new(id, Role::Radio, r.rect, name(c)).selected(c == now));
            if r.clicked {
                chosen = Some(c);
            }
        }
    });
    chosen
}
