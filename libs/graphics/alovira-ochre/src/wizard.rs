//! Windows that ask one thing after the other: the installer and the first setup. A panel at the
//! left shows the steps, over layers of ochre that rise with each of them.

use alovira_core::access::Role;
use alovira_core::{AccessNode, Color, Corners, Id, ImageId, Insets, Motion, Order, Rect, Response, Sense, Surface, TextStyle, Ui, Vec2, Weight, rect, vec2};
use alovira_icons as icons;
use alovira_widgets::{Scroll, Widgets};

/// The size of such a window where the screen has room for it.
pub const SIZE: (i32, i32) = (920, 600);
const PANEL: f32 = 248.0;
/// Narrower windows show the steps in one line above the page.
const ROOM_FOR_PANEL: f32 = 660.0;
const SIDE: f32 = 40.0;
const FOOT: f32 = 72.0;
const CLAY: Color = Color::hex(0x2a1912);
/// From the ground up.
const LAYERS: [[u8; 3]; 5] = [[0x5a, 0x26, 0x18], [0x8f, 0x3a, 0x1f], [0xc0, 0x5c, 0x26], [0xdf, 0x8b, 0x35], [0xf3, 0xbf, 0x74]];

/// The size of the window on this screen.
pub fn size() -> (f32, f32) {
    let screen = rt::win::screen_info();
    let width = (screen.width as i32 - 80).clamp(420, SIZE.0);
    let height = (screen.height as i32 - abi::win::BAR_H - abi::win::TITLE_H - 60).clamp(400, SIZE.1);
    (width as f32, height as f32)
}

/// Shows step `at` (from 0; the number of steps when all is done) with its page, which scrolls when
/// it is long, and the buttons below it.
pub fn wizard<T>(ui: &mut Ui, about: &str, steps: &[&str], at: usize, state: &mut T, page: impl FnOnce(&mut T, &mut Ui), foot: impl FnOnce(&mut T, &mut Ui)) {
    let (id, all) = (ui.id(), ui.area());
    let wide = all.width() >= ROOM_FOR_PANEL;
    let mut left = all.min.x;
    if wide {
        // Up to the top of the window, unless its buttons are there.
        let top = if rt::config_get(abi::config::BUTTONS_LEFT) == 1 { all.min.y } else { 0.0 };
        panel(ui, id.with("panel"), rect(all.min.x, top, PANEL, all.max.y - top), about, steps, at);
        left += PANEL;
    }
    let side = if wide { SIDE } else { 24.0 };
    let width = all.max.x - left;
    ui.at(id.with("page"), rect(left, all.min.y, width, all.height() - FOOT), |ui| {
        Scroll::vertical().id(("page", at)).show(ui, |ui| {
            ui.padded(Insets { left: side, top: if wide { 20.0 } else { 12.0 }, right: side, bottom: 16.0 }, |ui| {
                ui.spacing = 16.0;
                if !wide {
                    line(ui, steps, at);
                }
                page(state, ui);
            });
        });
    });
    let below = rect(left + side, all.max.y - FOOT + 10.0, width - 2.0 * side, FOOT - 24.0);
    ui.at(id.with("foot"), below, |ui| ui.row_right(|ui| foot(state, ui)));
}

/// The question of a page, and what it is about.
pub fn question(ui: &mut Ui, title: &str, text: &str) {
    let style = TextStyle::new(ui.ctx.theme.title_size + 5.0).weight(Weight::Bold);
    let ink = ui.surface.text();
    ui.text_as(title, &style, ink, Role::Heading);
    if !text.is_empty() {
        let (style, ink) = (TextStyle::new(ui.ctx.theme.body_size + 1.0), ui.surface.secondary());
        ui.spacing = 6.0;
        ui.text_as(text, &style, ink, Role::Label);
        ui.spacing = 16.0;
        ui.allocate(vec2(1.0, 4.0));
    }
}

/// The steps in one line, for small windows.
fn line(ui: &mut Ui, steps: &[&str], at: usize) {
    let now = at.min(steps.len() - 1);
    ui.caption(format!("{} / {}  ·  {}", now + 1, steps.len(), steps[now]));
    let r = ui.allocate(vec2(ui.available_width(), 4.0));
    let (back, accent) = (ui.surface.fill(), ui.ctx.theme.accent);
    let mut p = ui.painter();
    p.fill(r, Corners::Capsule, back);
    p.fill(rect(r.min.x, r.min.y, r.width() * (now + 1) as f32 / steps.len() as f32, 4.0), Corners::Capsule, accent);
}

fn panel(ui: &mut Ui, id: Id, r: Rect, about: &str, steps: &[&str], at: usize) {
    ui.layer(Order::Content, id, r, Surface { glass: false, darkness: 1.0, contrast: false }, |ui| {
        ui.painter().fill(r, 0.0, CLAY);
        let share = (at as f32 / (steps.len() - 1) as f32).min(1.0);
        let share = ui.ctx.animate(id.with("rise"), share, Motion::new(0.7, 1.0));
        let whole = vec2(r.width(), (0.5 * r.height()).round());
        if let Some(picture) = layers(ui, id, whole) {
            let seen = whole.y * (0.34 + 0.66 * share);
            ui.clipped(r, |ui| ui.painter().image(rect(r.min.x, r.max.y - seen, whole.x, whole.y), 0.0, picture));
        }
        let white = Color::WHITE;
        let x = r.min.x + 28.0;
        let mut y = r.min.y + 28.0;
        let name = ui.layout_text("Ochre-OS", &TextStyle::new(20.0).weight(Weight::Bold), None);
        ui.painter().text(vec2(x, y), &name, white);
        y += name.size.y + 2.0;
        let text = ui.layout_text(about, &TextStyle::new(13.0), Some(r.width() - 48.0));
        ui.painter().text(vec2(x, y), &text, white.alpha(0.66));
        y += text.size.y + 28.0;
        for (i, step) in steps.iter().enumerate() {
            let (done, now) = (i < at, i == at);
            let dot = Rect::from_center_size(vec2(x + 11.0, y + 11.0), Vec2::splat(22.0));
            let label = ui.layout_text(step, &TextStyle::new(14.0).weight(if now { Weight::Semibold } else { Weight::Regular }), Some(r.width() - 80.0));
            let number = ui.layout_text(&(i + 1).to_string(), &TextStyle::new(12.0).weight(Weight::Semibold), None);
            let mut p = ui.painter();
            let ochre = Color::hex(0xf0a04b);
            match (done, now) {
                (true, _) => p.icon(dot.center(), 16.0, icons::CHECK, ochre),
                (_, true) => {
                    p.fill(dot, Corners::Capsule, ochre);
                    p.text_centered(dot, &number, CLAY, 1.0);
                }
                _ => {
                    p.stroke(dot, Corners::Capsule, 1.0, white.alpha(0.3));
                    p.text_centered(dot, &number, white.alpha(0.6), 1.0);
                }
            }
            p.text(vec2(x + 34.0, y + 11.0 - 0.5 * label.size.y), &label, white.alpha(if now { 1.0 } else { 0.66 }));
            ui.describe(|| AccessNode::new(id.with(("step", i)), Role::Label, dot, (*step).to_owned()).selected(now));
            y += 38.0;
        }
    });
}

/// The picture of the layers, which is kept until the window has another size.
fn layers(ui: &mut Ui, id: Id, size: Vec2) -> Option<ImageId> {
    let scale = ui.ctx.pixels_per_point();
    let side = |v: f32| ((v * scale).round() as u32).max(1);
    let (width, height) = (side(size.x), side(size.y));
    let key = id.with("layers");
    if let Some((w, h, image)) = ui.ctx.try_get::<(u32, u32, ImageId)>(key) {
        if (w, h) == (width, height) {
            return Some(image);
        }
        ui.ctx.remove_image(image);
    }
    let image = ui.ctx.add_image(width, height, paint(width, height))?;
    ui.ctx.set(key, (width, height, image));
    Some(image)
}

/// How far down layer `i` begins, in shares of the height, at `x` from 0 to 1.
fn edge(i: usize, x: f32) -> f32 {
    let i = i as f32;
    let wave = 0.055 * (x * 4.1 + i * 1.7).sin() + 0.022 * (x * 9.3 - i * 2.3).sin();
    // The highest one stays inside of the picture.
    0.8 - 0.175 * i + wave * (1.0 - 0.1 * i)
}

fn paint(width: u32, height: u32) -> Vec<u8> {
    let mut rgba = vec![0; (width * height * 4) as usize];
    for x in 0..width {
        let edges: [f32; LAYERS.len()] = std::array::from_fn(|i| edge(i, x as f32 / width as f32) * height as f32);
        for y in 0..height {
            let mut c = [0.0; 4];
            for (i, color) in LAYERS.iter().enumerate().rev() {
                // The edge is soft over one pixel, and a layer throws a little shadow on the one behind it.
                let inside = (y as f32 + 0.5 - edges[i] + 0.5).clamp(0.0, 1.0);
                let shade = 1.0 - 0.16 * (1.0 - (edges[i] - y as f32) / (0.05 * height as f32)).clamp(0.0, 1.0) * (1.0 - inside);
                for k in 0..3 {
                    c[k] = c[k] * shade * (1.0 - inside) + f32::from(color[k]) * inside;
                }
                c[3] = c[3] * (1.0 - inside) + 255.0 * inside;
            }
            // Straight colors: what is half covered keeps the color of its layer.
            let part = (c[3] / 255.0).max(1.0 / 255.0);
            let at = ((y * width + x) * 4) as usize;
            for k in 0..3 {
                rgba[at + k] = (c[k] / part).min(255.0) as u8;
            }
            rgba[at + 3] = c[3] as u8;
        }
    }
    rgba
}

/// One of a few things to choose from.
pub struct Tile<'a> {
    pub title: &'a str,
    pub text: &'a str,
    /// Draws what it stands for. The size is for the largest text that fits.
    pub art: &'a dyn Fn(&mut Ui, Rect),
}

/// Tiles next to each other, of which one is chosen. Returns whether that has changed.
pub fn tiles(ui: &mut Ui, key: &str, chosen: &mut usize, art: f32, tiles: &[Tile]) -> bool {
    const GAP: f32 = 14.0;
    const IN: f32 = 14.0;
    let n = tiles.len() as f32;
    let width = ((ui.available_width() - GAP * (n - 1.0)) / n).floor();
    let theme = &ui.ctx.theme;
    let (strong, body) = (TextStyle::new(theme.body_size + 1.0).weight(Weight::Semibold), theme.body());
    let words: Vec<_> = tiles
        .iter()
        .map(|t| {
            let text = (!t.text.is_empty()).then(|| ui.layout_text(t.text, &body, Some(width - 2.0 * IN)));
            (ui.layout_text(t.title, &strong, Some(width - 2.0 * IN - 26.0)), text)
        })
        .collect();
    let high = |(title, text): &(_, Option<_>)| -> f32 {
        let title: &std::sync::Arc<alovira_core::TextLayout> = title;
        title.size.y + text.as_ref().map_or(0.0, |t: &std::sync::Arc<alovira_core::TextLayout>| t.size.y + 4.0)
    };
    // The picture keeps the same distance to three sides, and to the words.
    let above = if art > 0.0 { 8.0 + art + 10.0 } else { IN };
    let height = above + words.iter().map(high).fold(0.0, f32::max) + IN;
    let mut changed = false;
    ui.row(|ui| {
        ui.spacing = GAP;
        for (i, (tile, (title, text))) in tiles.iter().zip(&words).enumerate() {
            let id = ui.id().with((key, i));
            let r = ui.allocate_response(id, vec2(width, height), Sense::Click);
            if r.clicked && *chosen != i {
                (*chosen, changed) = (i, true);
                ui.ctx.request_repaint();
            }
            let on = *chosen == i;
            choice(ui, &r, on, 16.0);
            let a = r.rect;
            if art > 0.0 {
                (tile.art)(ui, rect(a.min.x + 8.0, a.min.y + 8.0, a.width() - 16.0, art));
            }
            let y = a.min.y + above;
            let s = ui.surface;
            radio(ui, vec2(a.max.x - IN - 9.0, y + 0.5 * title.size.y), on);
            let mut p = ui.painter();
            p.text(vec2(a.min.x + IN, y), title, s.text());
            if let Some(text) = text {
                p.text(vec2(a.min.x + IN, y + title.size.y + 4.0), text, s.secondary());
            }
            ui.describe(|| AccessNode::new(id, Role::Radio, a, tile.title.to_owned()).selected(on));
        }
    });
    changed
}

/// The ground of something to choose, with a line around it that tells whether it is chosen.
pub fn choice(ui: &mut Ui, r: &Response, on: bool, round: f32) {
    let corners = ui.ctx.theme.corners(round, r.rect.size());
    let (accent, dark, s) = (ui.ctx.theme.accent, ui.ctx.theme.dark, ui.surface);
    let mut p = ui.painter();
    p.fill(r.rect, corners, if dark { Color::WHITE.alpha(0.06) } else { Color::WHITE });
    if on {
        p.fill(r.rect, corners, accent.alpha(0.07));
        p.stroke(r.rect, corners, 2.0, accent);
    } else {
        p.stroke(r.rect, corners, 1.0, if r.hovered { s.tertiary() } else { s.separator() });
    }
}

/// The mark of what can be chosen.
pub fn radio(ui: &mut Ui, center: Vec2, on: bool) {
    let (accent, s) = (ui.ctx.theme.accent, ui.surface);
    let dot = Rect::from_center_size(center, Vec2::splat(18.0));
    let mut p = ui.painter();
    if on {
        p.fill(dot, Corners::Capsule, accent);
        p.icon(center, 11.0, icons::CHECK, Color::WHITE);
    } else {
        p.stroke(dot, Corners::Capsule, 1.5, s.tertiary());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layers_lie_above_each_other_inside_of_the_picture() {
        for x in 0..=100 {
            let e: Vec<f32> = (0..LAYERS.len()).map(|i| edge(i, x as f32 / 100.0)).collect();
            assert!(e.windows(2).all(|p| p[1] < p[0]), "{e:?}");
            assert!(e[LAYERS.len() - 1] > 0.0 && e[0] < 1.0, "{e:?}");
        }
        let p = paint(40, 60);
        assert_eq!((p.len(), p[3], p[p.len() - 1]), (40 * 60 * 4, 0, 255));
    }
}
