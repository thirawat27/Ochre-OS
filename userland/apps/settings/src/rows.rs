//! What a page is made of: groups, cards and rows, a row that opens a deeper page, and one that
//! unfolds. `docs/DESIGN.md` tells when to use which.

use std::cell::Cell;

use alovira::access::{AccessNode, Role};
use alovira::prelude::*;
use alovira::{Key, icons};

use crate::{Section, notes};

/// Colors of the ground, warm like the pigment: the window and its column, the sheet that a page
/// is on, and the cards on it.
#[derive(Clone, Copy)]
pub struct Ground {
    pub window: Color,
    pub sheet: Color,
    pub card: Color,
    pub line: Color,
}

pub fn ground(theme: &Theme) -> Ground {
    let strong = theme.increase_contrast;
    if theme.dark {
        let line = Color::rgba(1.0, 0.94, 0.86, if strong { 0.34 } else { 0.075 });
        Ground { window: Color::hex(0x141110), sheet: Color::hex(0x1c1917), card: Color::hex(0x282421), line }
    } else {
        let line = Color::rgba(0.24, 0.16, 0.08, if strong { 0.45 } else { 0.09 });
        Ground { window: Color::hex(0xe8e1d6), sheet: Color::hex(0xf6f2ec), card: Color::hex(0xfffefc), line }
    }
}

thread_local! {
    static SECTION: Cell<Section> = const { Cell::new(Section::Home) };
    /// Rows in this card so far; `None` outside of one.
    static ROWS: Cell<Option<usize>> = const { Cell::new(None) };
    static DOOR: Cell<Option<&'static str>> = const { Cell::new(None) };
}

/// The page that is drawn now: rows find their notes by it.
pub fn on_page(section: Section) {
    SECTION.set(section);
}

/// The deeper page whose row was clicked.
pub fn opened() -> Option<&'static str> {
    DOOR.take()
}

/// Goes to a deeper page of this section.
pub fn go_in(title: &'static str) {
    DOOR.set(Some(title));
}

/// Groups rows on a surface. It has the size of the last frame, as all that is drawn below its
/// content.
pub fn card<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    let before = ROWS.replace(Some(0));
    let inside = |ui: &mut Ui| {
        ui.spacing = 8.0;
        content(ui)
    };
    // What the user has chosen as a material counts here as well.
    let r = if ui.ctx.theme.regular.finish.is_glass() {
        let id = ui.name("card");
        let kept = ui.ctx.try_get::<f32>(id).unwrap_or_else(|| {
            ui.ctx.request_relayout();
            0.0
        });
        let place = Rect::from_min_size(ui.cursor(), vec2(ui.available_width(), kept));
        let g = ground(&ui.ctx.theme);
        if kept > 0.0 {
            let round = ui.ctx.theme.corners(14.0, place.size());
            ui.painter().fill(place, round, g.card);
            ui.painter().stroke(place, round, 1.0, g.line);
        }
        // The space above and below is part of the content: `padded` takes both from what is left
        // of the visible page, which is nothing for a card that begins below it.
        let placed = ui.padded(Insets::symmetric(16.0, 0.0), |ui| {
            ui.space(10.0);
            let r = inside(ui);
            ui.space(10.0);
            r
        });
        if (placed.rect.height() - kept).abs() > 0.5 {
            ui.ctx.set(id, placed.rect.height());
            ui.ctx.request_relayout();
        }
        placed.inner
    } else {
        ui.card(inside).inner
    };
    ROWS.set(before);
    r
}

/// A card with a title above it.
pub fn section<R>(ui: &mut Ui, title: &str, content: impl FnOnce(&mut Ui) -> R) -> R {
    let width = ui.available_width();
    ui.keyed(("group", title), |ui| {
        ui.column(width, |ui| {
            ui.spacing = 6.0;
            headline(ui, title);
            card(ui, content)
        })
        .inner
    })
    .inner
}

/// The title of a group, in line with what is in the card below it.
pub fn headline(ui: &mut Ui, title: &str) {
    let style = TextStyle::new(ui.ctx.theme.body_size).weight(Weight::Semibold).max_lines(1);
    let l = ui.layout_text(title, &style, Some(ui.available_width() - 16.0));
    let (r, ink) = (ui.allocate(vec2(ui.available_width(), l.size.y)), ui.surface.secondary());
    ui.painter().text(vec2(r.min.x + 4.0, r.min.y), &l, ink);
    let id = ui.name(("headline", title));
    ui.describe(|| AccessNode::new(id, Role::Heading, r, title));
}

/// A line between this row and the one before it.
fn part(ui: &mut Ui) {
    let Some(before) = ROWS.get() else { return };
    ROWS.set(Some(before + 1));
    if before > 0 {
        let (at, width) = (ui.cursor(), ui.available_width());
        let line = ground(&ui.ctx.theme).line;
        ui.painter().fill(rect(at.x, (at.y - 4.0).round(), width, 1.0), 0.0, line);
    }
}

/// The colored square behind an icon.
pub fn badge(ui: &mut Ui, center: Vec2, size: f32, icon: Icon, color: Color) {
    let r = Rect::from_center_size(center, Vec2::splat(size));
    let round = ui.ctx.theme.corners(0.3 * size, r.size());
    let mut p = ui.painter();
    p.fill(r, round, Paint::vertical(color.lerp(Color::WHITE, 0.14), color));
    p.icon(center, (0.6 * size).round(), icon, Color::WHITE);
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Kept {
    used: Vec2,
    free: f32,
    /// The controls do not fit next to the title.
    below: bool,
}

/// One setting: what it is, a line that says more, and its controls at the end. Without room next
/// to the title they go below it.
pub struct Row<'a> {
    title: &'a str,
    help: &'a str,
    badge: Option<(Icon, Color)>,
    image: Option<ImageId>,
    need: f32,
}

const GAP: f32 = 16.0;

impl<'a> Row<'a> {
    pub fn new(title: &'a str) -> Self {
        Self { title, help: "", badge: None, image: None, need: 0.0 }
    }

    pub fn help(self, help: &'a str) -> Self {
        Self { help, ..self }
    }

    pub fn badge(self, icon: Icon, color: Color) -> Self {
        Self { badge: Some((icon, color)), ..self }
    }

    pub fn image(self, image: Option<ImageId>) -> Self {
        Self { image, ..self }
    }

    /// The controls need so much width to be of use.
    pub fn need(self, need: f32) -> Self {
        Self { need, ..self }
    }

    pub fn show<R>(self, ui: &mut Ui, controls: impl FnOnce(&mut Ui) -> R) -> R {
        part(ui);
        let id = ui.name(("row", self.title));
        let full = ui.available_width();
        let lead = if self.badge.is_some() || self.image.is_some() { 40.0 } else { 0.0 };
        let (body, small) = (ui.ctx.theme.body(), ui.ctx.theme.caption());
        let mut natural = ui.layout_text(self.title, &body, None).size.x;
        if !self.help.is_empty() {
            // Enough for a few words in each line.
            natural = natural.max(ui.layout_text(self.help, &small, None).size.x.min(15.0 * small.size));
        }
        // What the title leaves to the controls. It does not depend on their size, or both would
        // push each other around.
        let free = (full - lead - natural.min(0.6 * full) - GAP).max((0.5 * full).min(100.0));
        let kept: Kept = ui.ctx.try_get(id).unwrap_or_else(|| {
            ui.ctx.request_relayout();
            Kept::default()
        });
        let below = self.need > free || (kept.below && kept.free == free);
        let room = if below { full - lead } else { full - lead - kept.used.x - if kept.used.x > 0.0 { GAP } else { 0.0 } };
        let title = ui.layout_text(self.title, &body, Some(room.max(40.0)));
        let help = (!self.help.is_empty()).then(|| ui.layout_text(self.help, &small, Some(room.clamp(40.0, 440.0))));
        let words = title.size.y + help.as_ref().map_or(0.0, |h| h.size.y + 2.0);
        let least = ui.ctx.theme.control_height;
        let (top, height) =
            if below { (words.max(20.0), words.max(20.0) + 8.0 + kept.used.y) } else { (words.max(least).max(kept.used.y), words.max(least).max(kept.used.y)) };
        let r = ui.allocate(vec2(full, height + 8.0));
        let middle = r.min.y + 4.0 + 0.5 * top;
        let (ink, quiet) = (ui.surface.text(), ui.surface.secondary());
        if let Some((icon, color)) = self.badge {
            badge(ui, vec2(r.min.x + 14.0, middle), 28.0, icon, color);
        } else if let Some(image) = self.image {
            ui.painter().image(Rect::from_center_size(vec2(r.min.x + 14.0, middle), Vec2::splat(28.0)), 0.0, image);
        }
        let at = vec2(r.min.x + lead, middle - 0.5 * words);
        ui.painter().text(at, &title, ink);
        if let Some(h) = &help {
            ui.painter().text(vec2(at.x, at.y + title.size.y + 2.0), h, quiet);
        }
        ui.describe(|| {
            let node = AccessNode::new(id, Role::Label, r, self.title);
            if self.help.is_empty() { node } else { node.value(self.help) }
        });
        let described = ui.ctx.described();
        let area = if below {
            Rect::from_min_max(vec2(at.x, r.min.y + 4.0 + top + 8.0), r.max)
        } else {
            let x = r.max.x - kept.used.x;
            Rect::from_min_max(vec2(x, middle - 0.5 * kept.used.y), vec2(x + free, r.max.y))
        };
        let placed = ui.at(id.with("controls"), area, |ui| {
            ui.spacing = 8.0;
            ui.row(controls)
        });
        let used = placed.inner.rect.size();
        let now = Kept { used, free, below: below || used.x > free + 1.0 };
        if (now.used - kept.used).length() > 0.25 || now.below != kept.below || now.free != kept.free {
            ui.ctx.set(id, now);
            ui.ctx.request_relayout();
        }
        ui.ctx.name_described(described, self.title);
        placed.inner.inner
    }

    /// The whole row can be clicked. `end` is drawn at its end: an icon, and how far it has turned.
    fn press(self, ui: &mut Ui, end: Icon, turned: f32, state: &str) -> Response {
        part(ui);
        let id = ui.name(("press", self.title));
        let full = ui.available_width();
        let lead = if self.badge.is_some() { 40.0 } else { 0.0 };
        let (body, small) = (ui.ctx.theme.body(), ui.ctx.theme.caption());
        let state = ui.layout_text(state, &body.max_lines(1), Some(0.45 * full));
        let room = (full - lead - state.size.x - 40.0).max(60.0);
        let title = ui.layout_text(self.title, &body, Some(room));
        let help = (!self.help.is_empty()).then(|| ui.layout_text(self.help, &small, Some(room)));
        let words = title.size.y + help.as_ref().map_or(0.0, |h| h.size.y + 2.0);
        let r = ui.allocate_response(id, vec2(full, words.max(ui.ctx.theme.control_height) + 8.0), Sense::Click);
        ui.focusable(&r);
        let place = r.rect.expand2(vec2(8.0, 0.0));
        let round = ui.ctx.theme.corners(9.0, place.size());
        let (ink, quiet, faint, fill) = (ui.surface.text(), ui.surface.secondary(), ui.surface.tertiary(), ui.surface.fill());
        if r.hovered {
            ui.ctx.set_cursor(Cursor::Hand);
            ui.painter().fill(place, round, fill);
        }
        let y = r.rect.center().y;
        if let Some((icon, color)) = self.badge {
            badge(ui, vec2(r.rect.min.x + 14.0, y), 28.0, icon, color);
        }
        let at = vec2(r.rect.min.x + lead, y - 0.5 * words);
        let mut p = ui.painter();
        p.text(at, &title, ink);
        if let Some(h) = &help {
            p.text(vec2(at.x, at.y + title.size.y + 2.0), h, quiet);
        }
        p.text(vec2(r.rect.max.x - 24.0 - state.size.x, y - 0.5 * state.size.y), &state, quiet);
        if end == icons::CHEVRON_DOWN {
            // Two lines instead of the icon, because they turn over.
            let (c, h) = (vec2(r.rect.max.x - 8.0, y), 2.2 - 4.4 * turned);
            p.line(vec2(c.x - 4.4, c.y - h), vec2(c.x, c.y + h), 1.5, faint);
            p.line(vec2(c.x, c.y + h), vec2(c.x + 4.4, c.y - h), 1.5, faint);
        } else {
            p.icon(vec2(r.rect.max.x - 8.0, y), 15.0, end, faint);
        }
        ui.focus_ring(id, place, round);
        r
    }

    /// Goes to a deeper page. `state` tells how it is there.
    pub fn door(self, ui: &mut Ui, state: &str) -> bool {
        let title = self.title.to_owned();
        let r = self.press(ui, icons::CHEVRON_RIGHT, 0.0, state);
        ui.describe(|| AccessNode::new(r.id, Role::Button, r.rect, title.as_str()).value(state));
        r.clicked
    }
}

fn help_for(title: &str) -> &'static str {
    let note = notes::NOTES.iter().find(|n| n.section == SECTION.get() && tr(n.title) == title);
    note.filter(|n| !n.help.is_empty()).map_or("", |n| tr(n.help))
}

/// A setting by its title on the screen, with what [`notes`] has to say about it.
pub fn row<R>(ui: &mut Ui, title: &str, need: f32, controls: impl FnOnce(&mut Ui) -> R) -> R {
    Row::new(title).help(help_for(title)).need(need).show(ui, controls)
}

/// A row that goes to a deeper page of this section. The title is the English one.
pub fn door(ui: &mut Ui, title: &'static str, help: &str, state: &str) {
    if Row::new(tr(title)).help(help).door(ui, state) {
        go_in(title);
    }
}

fn fold_id(title: &str) -> Id {
    Id::new(("fold", title))
}

/// Opens or closes what [`fold`] shows.
pub fn unfold(ctx: &mut Context, title: &str, open: bool) {
    ctx.set(fold_id(title), open);
    ctx.request_repaint();
}

/// A row that shows more below it when it is clicked. The title is the English one.
pub fn fold<R>(ui: &mut Ui, title: &'static str, help: &str, state: &str, content: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    let id = fold_id(title);
    let mut open: bool = ui.ctx.try_get(id).unwrap_or(false);
    let t = ui.ctx.animate(id.with("turn"), f32::from(open), Motion::new(0.3, 0.9));
    let from = ui.cursor().y;
    let r = Row::new(tr(title)).help(help).press(ui, icons::CHEVRON_DOWN, t, if open { "" } else { state });
    crate::find::mark(ui, tr(title), from, r.rect.height());
    ui.describe(|| AccessNode::new(r.id, Role::Button, r.rect, tr(title)).expanded(open));
    open ^= r.clicked;
    ui.ctx.set(id, open);
    ui.reveal(("fold", title), open, content)
}

/// Between the sections that share a page.
pub fn tabs(ui: &mut Ui, now: &mut usize, names: &[&str]) -> bool {
    let width = ui.available_width();
    let natural: f32 = names.iter().map(|n| ui.layout_text(n, &ui.ctx.theme.body(), None).size.x + 28.0).sum();
    // As wide as the words need, but never wider than the page.
    let r = ui.add(Segmented::new(now, names).width((natural + 8.0).max(0.6 * width).min(width)));
    r.changed
}

/// What stands above a page: the way there if it is a deeper one, its title, and what can be done
/// with it.
pub fn title(ui: &mut Ui, way: Option<&str>, title: &str, menu: impl FnOnce(&mut Ui)) -> bool {
    let mut up = false;
    if let Some(way) = way {
        let small = ui.ctx.theme.body();
        let l = ui.layout_text(way, &small, None);
        let id = ui.name("up");
        let r = ui.allocate_response(id, vec2(l.size.x + 24.0, l.size.y + 8.0), Sense::Click);
        ui.focusable(&r);
        let ink = if r.hovered { ui.surface.text() } else { ui.surface.secondary() };
        if r.hovered {
            ui.ctx.set_cursor(Cursor::Hand);
        }
        let y = r.rect.center().y;
        ui.painter().icon(vec2(r.rect.min.x + 7.0, y), 14.0, icons::CHEVRON_LEFT, ink);
        ui.painter().text(vec2(r.rect.min.x + 18.0, y - 0.5 * l.size.y), &l, ink);
        ui.focus_ring(id, r.rect, 6.0);
        ui.describe(|| AccessNode::new(id, Role::Link, r.rect, way));
        up = r.clicked;
    }
    let style = TextStyle::new(ui.ctx.theme.title_size).weight(Weight::Bold);
    let width = ui.available_width();
    let l = ui.layout_text(title, &style, Some(width - 48.0));
    let height = l.size.y.max(ui.ctx.theme.control_height);
    let (r, ink, id) = (ui.allocate(vec2(width, height)), ui.surface.text(), ui.name(("title", title)));
    ui.painter().text(vec2(r.min.x, r.center().y - 0.5 * l.size.y), &l, ink);
    ui.describe(|| AccessNode::new(id, Role::Heading, r, title));
    let side = ui.ctx.theme.control_height;
    ui.at(id.with("menu"), rect(r.max.x - side, r.center().y - 0.5 * side, side, side), menu);
    up
}

/// Whether Alt and this arrow were pressed.
pub fn alt(ui: &mut Ui, key: Key) -> bool {
    ui.ctx.input.modifiers.alt && ui.ctx.input.take_key(key)
}

/// A switch in the accent color, like all that is chosen. Its row has the title.
pub fn toggle(ui: &mut Ui, name: &str, on: &mut bool) -> Response {
    let accent = ui.ctx.theme.accent;
    ui.add(Toggle::new(name, on).hide_label().tint(accent))
}
