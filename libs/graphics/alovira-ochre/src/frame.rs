//! The title bar and the outline of a window. The window server knows where they are: it moves the
//! window and reacts to the buttons itself, also when the program does not answer.

use abi::win;
use alovira_core::{Color, Context, Corners, ImageId, Paint, Rect, Sense, TextStyle, Ui, Vec2, Weight, rect, vec2};
use alovira_icons as icons;

/// Between two of the buttons at the end, as in `libs/graphics/wm/src/draw.rs`.
const APART: f32 = 32.0;

pub struct Bar<'a> {
    pub title: &'a str,
    pub icon: Option<ImageId>,
    pub flags: u32,
    pub focused: bool,
    /// In points.
    pub height: f32,
    /// The buttons are at the left.
    pub left: bool,
    /// Filled with this, and all of it for the program.
    pub color: Option<Color>,
}

impl Bar<'_> {
    /// The bar with something of the program between the title and the buttons.
    pub fn show(&self, ui: &mut Ui, tools: impl FnOnce(&mut Ui)) {
        let id = ui.id().with("bar");
        let bar = rect(0.0, 0.0, ui.ctx.screen().width(), self.height);
        ui.at(id, bar, |ui| {
            if let Some(color) = self.color {
                ui.painter().fill(bar, 0.0, color);
            }
            let mut away = 0.5 * self.height;
            for (i, icon) in [icons::CLOSE, icons::MAXIMIZE, icons::MINUS].into_iter().enumerate() {
                if i == 1 && self.flags & win::RESIZABLE == 0 {
                    continue;
                }
                let x = if self.left { away } else { bar.max.x - away };
                let at = Rect::from_center_size(vec2(x, bar.center().y), Vec2::splat(28.0));
                let r = ui.interact(id.with(i), at, Sense::Hover);
                let ink = if self.focused { ui.surface.text() } else { ui.surface.tertiary() };
                let (fill, ink) = match (r.hovered, i) {
                    (false, _) => (Color::TRANSPARENT, ink),
                    (true, 0) => (Color::hex(0xc42b1c), Color::WHITE),
                    (true, _) => (ui.surface.fill(), ink),
                };
                let mut p = ui.painter();
                p.fill(at, Corners::Round(8.0), fill);
                p.icon(at.center(), 15.0, icon, ink);
                away += APART;
            }
            let buttons = away - 0.5 * APART + 8.0;
            let (mut from, end) = if self.left { (buttons, bar.max.x - 14.0) } else { (14.0, bar.max.x - buttons) };
            let faint = if self.focused { 1.0 } else { 0.5 };
            if let Some(icon) = self.icon.filter(|_| self.color.is_none()) {
                let at = rect(from, 0.5 * self.height - 9.0, 18.0, 18.0);
                ui.painter().faded(faint).image(at, 0.0, icon);
                from += 26.0;
            }
            if self.color.is_none() {
                let style = TextStyle::new(13.0).weight(Weight::Semibold).max_lines(1);
                let title = ui.layout_text(self.title, &style, Some((0.4 * (end - from)).max(40.0)));
                let ink = if self.focused { ui.surface.text() } else { ui.surface.secondary() };
                ui.painter().text(vec2(from, 0.5 * (self.height - title.size.y)), &title, ink);
                from += title.size.x + 16.0;
            }
            ui.at(id.with("tools"), rect(from, 0.0, (end - from).max(0.0), self.height), |ui| {
                ui.row(|ui| {
                    // The row is as high as the bar, so everything in it is in the middle.
                    ui.spacing = 0.0;
                    ui.allocate(vec2(0.0, self.height));
                    ui.spacing = 6.0;
                    tools(ui);
                });
            });
        });
    }

    /// What is below the bar.
    pub fn content(&self, ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
        let (id, all) = (ui.id(), ui.ctx.screen());
        let below = rect(0.0, self.height, all.width(), (all.height() - self.height).max(0.0));
        ui.at(id.with("content"), below, |ui| ui.clipped(below, content));
    }

    /// The line around the window.
    pub fn outline(&self, ui: &mut Ui) {
        let all = ui.ctx.screen();
        let edge = if ui.ctx.theme.dark { Color::WHITE.alpha(0.14) } else { Color::BLACK.alpha(0.14) };
        let inner = rect(0.5, 0.5, all.width() - 1.0, all.height() - 1.0);
        if inner.width() > 0.0 && inner.height() > 0.0 {
            ui.painter().stroke(inner, Corners::Round(win::radius(rt::config_get(abi::config::ROUNDNESS)) as f32), 1.0, Paint::Solid(edge));
        }
    }

    /// Where the last frame had something to click in the bar, in pixels from side to side. The
    /// rest of it moves the window.
    pub fn taken(&self, ctx: &Context, width: i32, scale: f32) -> Vec<[i32; 2]> {
        const STEP: i32 = 4;
        let mut taken: Vec<[i32; 2]> = Vec::new();
        let buttons = if self.flags & win::RESIZABLE == 0 { 2.0 } else { 3.0 };
        let buttons = ((0.5 * self.height + (buttons - 0.5) * APART) * scale) as i32;
        let (from, end) = if self.left { (buttons, width) } else { (0, width - buttons) };
        for x in (from..end).step_by(STEP as usize) {
            if !ctx.is_widget_at(vec2(x as f32, 0.5 * self.height * scale) / scale) {
                continue;
            }
            match taken.last_mut() {
                Some(last) if last[1] == x => last[1] = x + STEP,
                _ => taken.push([x, x + STEP]),
            }
        }
        taken.truncate(win::MAX_HEADER);
        taken
    }
}
