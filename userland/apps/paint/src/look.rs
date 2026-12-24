//! What the window shows.

use std::cell::RefCell;

use alovira::prelude::*;
use alovira::{Key, icons, kit};

use crate::draw::{Image, MOST, Part, mix};
use crate::files::After;
use crate::{Drag, Paint, Tool, What};

const PALETTE: [u32; 16] = [
    0x000000, 0x7f7f7f, 0x880015, 0xed1c24, 0xff7f27, 0xfff200, 0x22b14c, 0x00a2e8, //
    0xffffff, 0xc3c3c3, 0xb97a57, 0xffaec9, 0xffc90e, 0xefe4b0, 0xb5e61d, 0x3f48cc,
];

const TOOLS: [(Tool, &str, &str, Icon); 10] = [
    (Tool::Pencil, "Pencil", "P", icons::PENCIL),
    (Tool::Brush, "Brush", "B", icons::BRUSH),
    (Tool::Eraser, "Eraser", "E", icons::ERASER),
    (Tool::Fill, "Fill", "F", icons::PAINT_BUCKET),
    (Tool::Picker, "Colour picker", "I", icons::PIPETTE),
    (Tool::Line, "Line", "L", Icon::line("Line", "M5 19L19 5")),
    (Tool::Rectangle, "Rectangle", "R", icons::SQUARE),
    (Tool::Ellipse, "Ellipse", "O", icons::CIRCLE),
    (Tool::Text, "Text", "T", icons::TEXT),
    (Tool::Select, "Select and move", "S", icons::SQUARE_DASHED),
];

/// The picture goes to the renderer in squares of this size, so that only those are sent again
/// that have changed.
const TILE: i32 = 512;

/// How the picture lies in the window, and what the renderer has of it.
#[derive(Default)]
pub struct View {
    /// `None` shows all of it.
    zoom: Option<f32>,
    moved: Vec2,
    area: Option<Rect>,
    tiles: Vec<ImageId>,
    size: (i32, i32),
    touched: Option<Part>,
}

impl View {
    /// Shows all of a picture that is new or has another size.
    pub fn reset(&mut self) {
        (self.zoom, self.moved) = (None, Vec2::ZERO);
        self.touch_all();
    }

    pub fn touch(&mut self, p: Part) {
        self.touched = Some(self.touched.map_or(p, |t| t.and(p)));
    }

    pub fn touch_all(&mut self) {
        self.touch(Part { x0: 0, y0: 0, x1: MOST, y1: MOST });
    }

    fn scale(&self, i: &Image) -> f32 {
        let room = self.area.map_or(vec2(800.0, 500.0), |a| a.size() - Vec2::splat(24.0));
        self.zoom.unwrap_or_else(|| (room.x / i.w as f32).min(room.y / i.h as f32).clamp(0.02, 1.0))
    }

    /// The upper left corner of the picture.
    fn origin(&self, i: &Image) -> Vec2 {
        let (a, k) = (self.area.unwrap_or_default(), self.scale(i));
        let size = vec2(i.w as f32, i.h as f32) * k;
        // Not farther than until its edge is in the middle of the window.
        let most = size * 0.5;
        let p = a.center() + self.moved.max(-most).min(most) - size * 0.5;
        vec2(p.x.round(), p.y.round())
    }

    pub fn pan(&mut self, by: Vec2) {
        self.moved += by;
    }

    pub fn zoom(&mut self, by: f32, at: Option<Vec2>, i: &Image) {
        let (old, a) = (self.scale(i), self.area.unwrap_or_default());
        let new = (old * by).clamp(0.02, 32.0);
        // Whole pixels are sharp.
        let new = if (new - 1.0).abs() < 0.1 { 1.0 } else { new };
        let from = at.unwrap_or(a.center()) - a.center();
        self.moved = from - (from - self.moved) * (new / old);
        self.zoom = Some(new);
    }

    fn pixel(&self, at: Vec2, i: &Image) -> (i32, i32) {
        let p = (at - self.origin(i)) / self.scale(i);
        (p.x.floor() as i32, p.y.floor() as i32)
    }

    /// The first pixel that the window shows, for something new.
    pub fn corner(&self, i: &Image) -> (i32, i32) {
        let p = self.pixel(self.area.unwrap_or_default().min, i);
        (p.0.clamp(0, i.w - 1), p.1.clamp(0, i.h - 1))
    }

    fn upload(&mut self, ctx: &mut Context, i: &Image) {
        if self.size != (i.w, i.h) {
            self.tiles.drain(..).for_each(|t| ctx.remove_image(t));
            self.size = (i.w, i.h);
            self.touch_all();
        }
        let Some(touched) = self.touched.take().filter(|t| !t.is_empty()) else { return };
        let parts = tiles(i);
        let is_new = self.tiles.is_empty();
        for (n, p) in parts.enumerate() {
            let hit = touched.x0 < p.x1 && p.x0 < touched.x1 && touched.y0 < p.y1 && p.y0 < touched.y1;
            if !hit && !is_new {
                continue;
            }
            let row = |y: i32| &i.px[(y * i.w + p.x0) as usize..(y * i.w + p.x1) as usize];
            let rgba = (p.y0..p.y1).flat_map(row).flat_map(|c| [(c >> 16) as u8, (c >> 8) as u8, *c as u8, 255]).collect();
            let (w, h) = (p.width() as u32, p.height() as u32);
            match self.tiles.get(n) {
                Some(t) => _ = ctx.update_image(*t, w, h, rgba),
                None => self.tiles.extend(ctx.add_image(w, h, rgba)),
            }
        }
    }
}

fn tiles(i: &Image) -> impl Iterator<Item = Part> + use<> {
    let (w, h) = (i.w, i.h);
    (0..h)
        .step_by(TILE as usize)
        .flat_map(move |y| (0..w).step_by(TILE as usize).map(move |x| Part { x0: x, y0: y, x1: (x + TILE).min(w), y1: (y + TILE).min(h) }))
}

/// Writes text into the picture and tells where.
pub fn write(ctx: &mut Context, to: &mut Image, text: &str, size: i32, at: (i32, i32), color: u32) -> Part {
    let layout = ctx.text.layout(text, &TextStyle::new(size as f32), None);
    let mut all = Part::default();
    for g in &layout.glyphs {
        let (key, [x, y]) = g.place(vec2(at.0 as f32, at.1 as f32), 1.0);
        let Some(i) = ctx.text.rasterize(key) else { continue };
        let (x0, y0) = (x + i.left, y - i.top);
        let p = to.inside(Part { x0, y0, x1: x0 + i.width as i32, y1: y0 + i.height as i32 });
        for y in p.y0..p.y1 {
            for x in p.x0..p.x1 {
                let n = (y - y0) as usize * i.width as usize + (x - x0) as usize;
                let (ink, k) = match i.data.get(4 * n..4 * n + 4).filter(|_| i.colored) {
                    Some(c) => (u32::from_be_bytes([0, c[0], c[1], c[2]]), c[3]),
                    None => (color, i.data.get(n).copied().unwrap_or(0)),
                };
                let to = &mut to.px[(y * to.w + x) as usize];
                *to = mix(*to, ink, f32::from(k) / 255.0);
            }
        }
        all = all.and(p);
    }
    all
}

fn color_of(c: u32) -> Color {
    Color::hex(c & 0xff_ffff)
}

fn number_of(c: Color) -> u32 {
    let part = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    part(c.r) << 16 | part(c.g) << 8 | part(c.b)
}

impl Paint {
    pub fn bar(&mut self, ui: &mut Ui) {
        let narrow = kit::is_narrow(ui);
        if narrow {
            let now = TOOLS.iter().find(|t| t.0 == self.tool).unwrap_or(&TOOLS[0]);
            MenuButton::icon_only(now.3).name(tr("Tools")).show(ui, |ui| {
                for (t, name, k, icon) in TOOLS {
                    if ui.add(MenuItem::new(tr(name)).icon(icon).shortcut(k).checked(t == self.tool)).clicked {
                        self.choose_tool(t);
                    }
                }
            });
        }
        let (back, ahead) = self.history.can();
        for (on, icon, tip, undo) in [(back, Icon::Undo, "Undo", true), (ahead, icons::REDO, "Redo", false)] {
            let keys = if undo { "Ctrl+Z" } else { "Ctrl+Y" };
            if ui.enabled(on, |ui| ui.add(Button::icon_only(icon)).tooltip(ui, &format!("{} ({keys})", tr(tip))).clicked) {
                self.undo(undo);
            }
        }
        if !narrow {
            let percent = (self.view.scale(&self.now.image) * 100.0).round();
            if ui.add(Button::new(format!("{percent}%")).id("zoom")).tooltip(ui, tr("Fit or actual size")).clicked {
                self.view.moved = Vec2::ZERO;
                self.view.zoom = if self.view.zoom.is_none() { Some(1.0) } else { None };
            }
            ui.secondary(format!("{} × {}", self.now.image.w, self.now.image.h));
        }
        ui.row_right(|ui| {
            MenuButton::icon_only(Icon::More).name(tr("More")).menu_width(240.0).show(ui, |ui| ui.enabled(!self.reads, |ui| self.menu(ui)));
            if self.busy {
                ui.spinner();
            } else {
                let save = if narrow { Button::icon_only(icons::SAVE) } else { Button::new(tr("Save")).icon(icons::SAVE) };
                if ui.add(save.prominent().id("save")).tooltip(ui, "Ctrl+S").clicked {
                    self.save(ui.ctx, false);
                }
            }
        });
    }

    fn menu(&mut self, ui: &mut Ui) {
        let mut item = |name: &str, icon: Icon, keys: &str| ui.add(MenuItem::new(tr(name)).icon(icon).shortcut(keys)).clicked;
        let (new, open, save) = (item("New", icons::PLUS, "Ctrl+N"), item("Open", icons::FOLDER_OPEN, "Ctrl+O"), item("Save as…", icons::SAVE, "Ctrl+Shift+S"));
        let size = item("Canvas size…", icons::EXPAND, "");
        let (all, paste) = (item("Select all", icons::SQUARE_DASHED, "Ctrl+A"), self.copied.is_some() && item("Paste", icons::PASTE, "Ctrl+V"));
        let (more, less, fit) =
            (item("Zoom in", icons::ZOOM_IN, "Ctrl++"), item("Zoom out", icons::ZOOM_OUT, "Ctrl+−"), item("Fit", icons::MAXIMIZE, "Ctrl+0"));
        if new {
            self.begin(ui.ctx, After::New);
        }
        if open {
            self.begin(ui.ctx, After::Open);
        }
        if save {
            self.save(ui.ctx, true);
        }
        if size {
            self.settle();
            self.resize = (true, self.now.image.w, self.now.image.h);
        }
        if all {
            self.select_all();
        }
        if let Some(i) = self.copied.clone().filter(|_| paste) {
            self.lay(i);
        }
        if more || less {
            self.view.zoom(if more { 1.25 } else { 0.8 }, None, &self.now.image);
        }
        if fit {
            self.view.reset();
        }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        let me = RefCell::new(self);
        kit::beside(ui, |ui| me.borrow_mut().tools(ui), 0.0, |_| {}, |ui| me.borrow_mut().paper(ui));
        me.into_inner().dialogs(ui);
    }

    fn tools(&mut self, ui: &mut Ui) {
        for row in TOOLS.chunks(5) {
            ui.grid(5, 4.0, |ui, i| {
                let (tool, name, k, icon) = row[i];
                if ui.add(Button::icon_only(icon).id(name).selected(self.tool == tool)).tooltip(ui, &format!("{} ({k})", tr(name))).clicked {
                    self.choose_tool(tool);
                }
            });
        }
        ui.space(2.0);
        ui.strong(tr(TOOLS.iter().find(|t| t.0 == self.tool).map_or("", |t| t.1)));
        self.options(ui);
        ui.space(6.0);
        ui.strong(tr("Colours"));
        self.inks(ui);
        for row in PALETTE.chunks(8) {
            ui.grid(8, 4.0, |ui, i| self.swatch(ui, row[i]));
        }
        ui.caption(tr("The right button of the mouse draws with the second colour."));
    }

    /// What there is to set for the tool.
    fn options(&mut self, ui: &mut Ui) {
        let size = if self.tool == Tool::Text { Some((&mut self.text_size, 8..=200)) } else { None };
        let has_size = self.tool.tip().is_some() || self.tool.shape().is_some();
        if let Some((value, range)) = size.or(has_size.then_some((&mut self.size, 1..=64))) {
            ui.caption(format!("{} {value} px", tr("Size")));
            if ui.add(Slider::new(tr("Size"), value, range)).changed {
                self.moved = true;
            }
        }
        if self.tool.shape().is_some_and(|s| s != crate::draw::Shape::Line) {
            ui.toggle(tr("Filled"), &mut self.filled);
        }
        match self.tool {
            Tool::Text => _ = ui.caption(tr("Click where the text begins.")),
            Tool::Select => _ = ui.caption(tr("Drag over a part, then drag it to another place.")),
            t if t.shape().is_some() => _ = ui.caption(tr("Hold Shift for even sides.")),
            _ => {}
        }
    }

    /// The two colors, and what swaps them.
    fn inks(&mut self, ui: &mut Ui) {
        ui.row(|ui| {
            for (i, name) in [tr("Colour"), tr("Second colour")].into_iter().enumerate() {
                let mut c = color_of(self.colors[i]);
                if ui.add(ColorPicker::new(name, &mut c).palette(&PALETTE.map(color_of)).hex_field()).tooltip(ui, name).changed {
                    self.colors[i] = number_of(c);
                    self.moved = true;
                }
            }
            if ui.add(Button::icon_only(icons::SWAP).plain()).tooltip(ui, &format!("{} (X)", tr("Swap the colours"))).clicked {
                self.colors.swap(0, 1);
                self.moved = true;
            }
        });
    }

    fn swatch(&mut self, ui: &mut Ui, c: u32) {
        let id = ui.name(c);
        let side = ui.available_width();
        let r = ui.allocate_response(id, vec2(side, side), Sense::Click);
        ui.focusable(&r);
        let edge = if self.colors[0] == c { ui.surface.text() } else { ui.surface.separator() };
        let round = Corners::Round(5.0);
        ui.painter().fill(r.rect, round, color_of(c));
        ui.painter().stroke(r.rect, round, if self.colors[0] == c { 2.0 } else { 1.0 }, edge);
        ui.focus_ring(id, r.rect, round);
        if r.clicked || r.secondary_clicked {
            self.colors[usize::from(r.secondary_clicked)] = c;
            self.moved = true;
        }
    }

    /// The picture, and what the pointer does on it.
    fn paper(&mut self, ui: &mut Ui) {
        let all = ui.area();
        self.view.area = Some(all);
        let id = ui.id().with("paper");
        let r = ui.interact(id, all, Sense::Drag);
        self.over = r.hovered;
        self.pointer(ui, &r);
        let turned = ui.ctx.wheel(id, all, true, true);
        let m = ui.ctx.input.modifiers;
        if m.command && turned.y != 0.0 {
            self.view.zoom(1.15f32.powf(turned.y / 56.0), r.pointer, &self.now.image);
        } else if turned != Vec2::ZERO {
            self.view.pan(if m.shift { vec2(turned.y, turned.x) } else { turned });
        }
        if self.moved {
            self.show_piece(ui.ctx);
        }
        self.view.upload(ui.ctx, &self.now.image);
        let (from, k) = (self.view.origin(&self.now.image), self.view.scale(&self.now.image));
        let place = |p: Part| {
            let at = |x: i32, y: i32| vec2((from.x + x as f32 * k).round(), (from.y + y as f32 * k).round());
            Rect::from_min_max(at(p.x0, p.y0), at(p.x1, p.y1))
        };
        let ground = if ui.ctx.theme.dark { Color::hex(0x141416) } else { Color::hex(0xdfe1e6) };
        ui.painter().fill(all, 0.0, ground);
        ui.painter().shadow(place(self.now.image.all()), 0.0, 14.0, Color::BLACK.alpha(0.3));
        for (t, p) in self.view.tiles.iter().zip(tiles(&self.now.image)) {
            ui.painter().image(place(p), 0.0, *t);
        }
        let two = |ui: &mut Ui, r: Rect, round: f32| {
            // Two lines are seen on every color.
            ui.painter().stroke(r.expand(1.0), Corners::Round(round), 1.0, Color::WHITE);
            ui.painter().stroke(r, Corners::Round(round), 1.0, Color::BLACK);
        };
        if let Some(s) = self.selected {
            two(ui, place(s), 0.0);
        }
        if let Some(p) = &self.piece
            && let What::Text(_) = p.what
        {
            let l = ui.layout_text("|", &TextStyle::new(self.text_size as f32), None);
            let r = place(if p.drawn.is_empty() { Part { x0: p.at.0, y0: p.at.1, x1: p.at.0 + 2, y1: p.at.1 + l.size.y as i32 } } else { p.drawn });
            two(ui, r.expand(4.0), 3.0);
        }
        if let Some(at) = r.pointer.filter(|_| r.hovered && self.tool.tip().is_some()) {
            let eraser = self.tool == Tool::Eraser;
            let side = (if eraser {
                self.size * 2
            } else if self.tool == Tool::Pencil {
                (self.size / 3).max(1)
            } else {
                self.size
            } as f32
                * k)
                .max(3.0);
            two(ui, Rect::from_center_size(at, Vec2::splat(side)), if eraser { 0.0 } else { 0.5 * side });
        }
        if r.hovered {
            ui.ctx.set_cursor(match self.tool {
                Tool::Text => Cursor::Text,
                Tool::Select if self.selected.is_some_and(|s| r.pointer.is_some_and(|p| place(s).contains(p))) => Cursor::Grab,
                _ => Cursor::Crosshair,
            });
        }
        if self.wrong.is_some() {
            let mut shown = true;
            ui.padded(12.0, |ui| Banner::error(self.wrong.as_deref().unwrap_or("")).dismissible(&mut shown).show(ui));
            if !shown {
                self.wrong = None;
            }
        }
        self.shelf(ui);
    }

    fn pointer(&mut self, ui: &mut Ui, r: &alovira::Response) {
        let m = ui.ctx.input.modifiers;
        let right = self.right.take();
        if (r.pressed || right.is_some()) && !self.reads {
            ui.ctx.set_focus(None);
            let at = right.unwrap_or(ui.ctx.input.press_origin);
            let at = self.view.pixel(at, &self.now.image);
            self.press(at, right.is_some());
        }
        if self.drag.is_some() {
            let trail = std::mem::take(&mut self.trail);
            // A shape only needs the last place.
            let skip = if matches!(self.drag, Some(Drag::Stroke(..))) { 0 } else { trail.len().saturating_sub(1) };
            for p in &trail[skip..] {
                let p = self.view.pixel(*p, &self.now.image);
                self.drag_to(p, m.shift, m.command);
            }
            if !r.held && !self.right_held {
                self.drag = None;
            }
        }
    }

    /// What belongs to the selection or the text, and in a narrow window to the tool.
    fn shelf(&mut self, ui: &mut Ui) {
        let narrow = ui.ctx.screen().width() < kit::NARROW;
        let writes = matches!(self.piece.as_ref().map(|p| &p.what), Some(What::Text(_)));
        let shown = writes || (narrow || self.selected.is_some()) && self.drag.is_none();
        kit::shelf(ui, shown, |ui| {
            if let Some(What::Text(t)) = self.piece.as_mut().map(|p| &mut p.what) {
                let width = (ui.ctx.screen().width() - 160.0).min(300.0);
                let r = ui.add(TextField::new(tr("Text"), t).width(width).max_length(500));
                self.moved |= r.changed;
                if t.is_empty() && !r.focused {
                    ui.ctx.set_focus(Some(r.id));
                }
                let done = r.submitted(ui) || ui.ctx.input.take_key(Key::Escape);
                if ui.add(Button::new(tr("Done")).prominent()).clicked || done {
                    ui.ctx.set_focus(None);
                    self.settle();
                }
                if self.moved {
                    ui.ctx.request_repaint();
                }
            } else if self.selected.is_some() {
                let items = [(icons::CUT, tr("Cut")), (icons::COPY, tr("Copy")), (icons::CROP, tr("Crop")), (icons::TRASH, tr("Delete"))];
                for (i, (icon, name)) in items.into_iter().enumerate() {
                    if ui.add(Button::icon_only(icon).plain()).tooltip(ui, name).clicked {
                        match i {
                            0 => {
                                self.copy();
                                self.delete();
                            }
                            1 => {
                                self.copy();
                                ui.toast_with(icons::CHECK, tr("Copied"));
                            }
                            2 => self.crop(),
                            _ => self.delete(),
                        }
                    }
                }
            } else {
                self.inks(ui);
                let (value, range) = if self.tool == Tool::Text { (&mut self.text_size, 8..=200) } else { (&mut self.size, 1..=64) };
                ui.add(Slider::new(tr("Size"), value, range).width(90.0));
                if self.tool.shape().is_some_and(|s| s != crate::draw::Shape::Line) {
                    ui.chip(tr("Filled"), &mut self.filled);
                }
            }
        });
    }

    fn dialogs(&mut self, ui: &mut Ui) {
        self.question(ui);
        let (mut open, mut w, mut h) = self.resize;
        let (mut size, mut cancel) = (None, false);
        ui.modal("size", &mut open, 300.0, |ui| {
            ui.subheading(tr("Canvas size"));
            ui.secondary(tr("New room has the second colour. The picture keeps its size."));
            ui.setting(tr("Width"), |ui| ui.add(NumberField::new(tr("Width"), &mut w).range(1..=MOST).width(120.0)));
            ui.setting(tr("Height"), |ui| ui.add(NumberField::new(tr("Height"), &mut h).range(1..=MOST).width(120.0)));
            ui.row_right(|ui| {
                cancel = ui.button(tr("Cancel")).clicked;
                if ui.add(Button::new(tr("Change")).prominent()).clicked {
                    size = Some(Part { x0: 0, y0: 0, x1: w, y1: h });
                }
            });
        });
        if let Some(p) = size {
            open = false;
            self.change_size(p);
        }
        self.resize = (open && !cancel, w, h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_keep_their_number() {
        for c in PALETTE {
            assert_eq!(number_of(color_of(c)), c);
        }
    }

    #[test]
    fn the_pixel_below_the_pointer_stays_there() {
        let i = Image::new(800, 500, 0);
        let mut v = View { area: Some(rect(0.0, 0.0, 400.0, 300.0)), ..View::default() };
        let at = vec2(120.0, 160.0);
        let before = v.pixel(at, &i);
        v.zoom(6.0, Some(at), &i);
        let after = v.pixel(at, &i);
        assert!((before.0 - after.0).abs() <= 2 && (before.1 - after.1).abs() <= 2, "{before:?} {after:?}");
    }

    #[test]
    fn tiles_cover_everything_once() {
        let i = Image::new(1100, 513, 0);
        assert_eq!(tiles(&i).map(|p| p.width() * p.height()).sum::<i32>(), 1100 * 513);
        assert_eq!(tiles(&i).count(), 6);
    }
}
