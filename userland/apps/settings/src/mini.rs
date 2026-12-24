//! The desktop as a small picture: how it is, and how it would be with another choice. Everything
//! in it follows the settings, so it needs no words.

use std::cell::RefCell;

use abi::config;
use alovira::access::{AccessNode, Role};
use alovira::prelude::*;
use alovira::{Outline, WALLPAPERS, theme_of, wizard};

use crate::get;

/// Width of the desktop to its height.
pub const SHAPE: f32 = 1.6;
/// How round these pictures are.
pub const ROUND: f32 = 10.0;

/// The pictures that can lie behind the windows, as small as they are shown.
#[derive(Clone, Default)]
pub struct Pictures {
    pub thumbs: Vec<Option<ImageId>>,
    /// The user's own one, and its width to its height.
    pub own: Option<(ImageId, f32)>,
}

thread_local! {
    static PICTURES: RefCell<Pictures> = RefCell::default();
}

pub fn keep(p: Pictures) {
    PICTURES.set(p);
}

pub fn picture(number: i64) -> Option<(ImageId, f32)> {
    PICTURES.with_borrow(|p| match number {
        crate::desktop::OWN => p.own,
        n => p.thumbs.get(usize::try_from(n).ok()?).copied().flatten().map(|i| (i, SHAPE)),
    })
}

/// The part of a picture that fills a place without changing its shape.
pub fn cover(place: Vec2, shape: f32) -> Rect {
    let here = place.x / place.y.max(1.0);
    Rect::from_center_size(vec2(0.5, 0.5), vec2((here / shape).min(1.0), (shape / here).min(1.0)))
}

/// The settings as they are, with some of them changed.
pub fn with<'a>(changed: &'a [(usize, i64)]) -> impl Fn(usize) -> i64 + 'a {
    move |key| changed.iter().find(|c| c.0 == key).map_or_else(|| get(key), |c| c.1)
}

/// Draws the desktop with these settings.
pub fn desk(ui: &mut Ui, r: Rect, setting: &dyn Fn(usize) -> i64) {
    let t = theme_of(setting);
    // Everything is measured in hundredths of the width.
    let u = r.width() / 100.0;
    let outline = Outline::new(r, ui.ctx.theme.corners(ROUND, r.size()));
    let bold = TextStyle::new(24.0).weight(Weight::Bold);
    let clock = ui.layout_text("10:09", &bold, None);
    let letters = ui.layout_text("Aa", &TextStyle { monospace: setting(config::FONT) == 1, ..bold }, None);
    let line = ui.surface.separator();
    let ground = Color::hex(setting(config::GROUND) as u32);
    let mut p = ui.painter().inside(outline);

    p.fill(r, 0.0, ground);
    if let Some((image, shape)) = picture(setting(config::WALLPAPER)) {
        p.image_part(r, 0.0, image, cover(r.size(), shape), Color::WHITE);
    }
    p.fill(r, 0.0, Color::BLACK.alpha(setting(config::PICTURE_DIM) as f32 / 100.0));

    // The bar is drawn larger than it is, or nobody would see what is on it.
    let bar = [6.4, 7.8, 9.4][(setting(config::BAR_SIZE) as usize).min(2)] * u;
    let above = setting(config::BAR_TOP) == 1;
    let hides = setting(config::BAR_HIDES) == 1;
    let strip = rect(r.min.x, if above { r.min.y } else { r.max.y - bar }, r.width(), bar);
    let room = rect(r.min.x, if above { r.min.y + bar } else { r.min.y }, r.width(), r.height() - bar);

    let ink = if ground.luma() > 0.7 && picture(setting(config::WALLPAPER)).is_none() { Color::hex(0x2a2320) } else { Color::WHITE };
    let icons = setting(config::DESK_ICONS);
    if icons > 0 {
        let side = [3.0, 4.2, 5.6][(icons as usize - 1).min(2)] * u;
        for i in 0..3 {
            let at = rect(room.min.x + 3.0 * u, room.min.y + 3.0 * u + i as f32 * (side + 2.2 * u), side, side);
            p.fill(at, 0.22 * side, ink.alpha(if i == 0 { 0.85 } else { 0.55 }));
        }
    }
    let time = |x: f32, y: f32| vec2(x, y);
    let k = 7.4 * u / 24.0;
    let size = clock.size * k;
    let at = match setting(config::DESK_CLOCK) {
        1 => Some(time(room.min.x + 3.0 * u, room.max.y - size.y - 1.5 * u)),
        2 => Some(time(room.center().x - 0.5 * size.x, room.min.y + 1.5 * u)),
        3 => Some(time(room.max.x - size.x - 3.0 * u, room.min.y + 1.0 * u)),
        _ => None,
    };
    if let Some(at) = at {
        p.text_scaled(at, &clock, ink.alpha(0.95), k);
    }

    // One window in the middle, with a bit of everything that programs show.
    let finish = &t.regular.finish;
    let (face, text) = if t.dark { (finish.dark, Color::hex(0xf4efe8)) } else { (finish.light, Color::hex(0x2a2320)) };
    let strong = if t.increase_contrast { 1.0 } else { 0.0 };
    let glass = setting(config::WINDOW_GLASS) == 1;
    let height = 0.7 * room.height();
    let w = rect(room.min.x + 25.0 * u, room.center().y - 0.44 * height, 52.0 * u, height);
    let round = 2.6 * u * t.roundness;
    let shadow = setting(config::SHADOWS) as f32 / 100.0;
    p.shadow(w.translate(vec2(0.0, 1.2 * u)), round, (4.5 * u * shadow.max(0.1)).max(1.0), Color::BLACK.alpha((0.34 * shadow).min(0.7)));
    p.fill(w, round, Color { a: 1.0, ..face }.alpha(if glass { 0.72 } else { 1.0 }));
    p.stroke(w, round, (0.25 * u).max(0.6), text.alpha(0.16 + 0.5 * strong));
    let left = setting(config::BUTTONS_LEFT) == 1;
    for i in 0..3 {
        let away = (3.2 + 3.4 * i as f32) * u;
        let x = if left { w.min.x + away } else { w.max.x - away };
        let dot = Rect::from_center_size(vec2(x, w.min.y + 3.1 * u), Vec2::splat(2.1 * u));
        p.fill(dot, u * 1.05, if i == 0 { Color::hex(0xd0503f) } else { text.alpha(0.32 + 0.3 * strong) });
    }
    let title = rect(if left { w.max.x - 14.0 * u } else { w.min.x + 2.6 * u }, w.min.y + 2.5 * u, 11.0 * u, 1.3 * u);
    p.fill(title, 0.6 * u, text.alpha(0.5 + 0.3 * strong));
    let body = rect(w.min.x + 2.6 * u, w.min.y + 6.6 * u, w.width() - 5.2 * u, w.height() - 9.2 * u);
    for i in 0..4 {
        let y = body.min.y + 3.4 * u * i as f32;
        if i == 0 {
            p.fill(rect(body.min.x, y, 12.0 * u, 2.8 * u), 0.9 * u * t.roundness, t.accent.alpha(0.28));
        }
        p.fill(rect(body.min.x + 1.0 * u, y + 0.9 * u, if i == 0 { 8.0 } else { 9.6 - i as f32 } * u, 1.0 * u), 0.5 * u, text.alpha(0.4 + 0.3 * strong));
    }
    let c = rect(body.min.x + 14.4 * u, body.min.y, body.width() - 14.4 * u, body.height());
    let paper = if t.dark { Color::WHITE.alpha(0.07) } else { Color::WHITE.alpha(0.75) };
    p.fill(c, 1.6 * u * t.roundness, paper);
    p.stroke(c, 1.6 * u * t.roundness, (0.2 * u).max(0.5), text.alpha(0.08 + 0.4 * strong));
    let big = 5.0 * u / 24.0 * (setting(config::TEXT_SIZE) as f32 / 100.0);
    p.text_scaled(vec2(c.min.x + 2.0 * u, c.min.y + 1.0 * u), &letters, text, big);
    let below = c.min.y + 1.6 * u + letters.size.y * big;
    p.fill(rect(c.min.x + 2.0 * u, below, 0.62 * c.width(), 1.0 * u), 0.5 * u, text.alpha(0.3 + 0.3 * strong));
    let foot = c.max.y - 5.4 * u;
    if foot > below {
        p.fill(rect(c.max.x - 12.0 * u, foot, 10.0 * u, 3.6 * u), 1.8 * u * t.roundness.min(1.0), t.accent);
        p.fill(rect(c.min.x + 2.0 * u, foot + 0.6 * u, 5.0 * u, 2.4 * u), 1.2 * u, t.accent);
        p.fill(Rect::from_center_size(vec2(c.min.x + 5.6 * u, foot + 1.8 * u), Vec2::splat(1.8 * u)), 0.9 * u, Color::WHITE);
    }

    let follows = setting(config::BAR_FOLLOWS) == 1 && !t.dark;
    let (dark, on) = if follows { (Color::hex(0xf1ece4), Color::hex(0x2a2320)) } else { (Color::hex(0x1b1715), Color::hex(0xf4efe8)) };
    let mut p = p.faded(if hides { 0.42 } else { 1.0 });
    p.fill(strip, 0.0, dark);
    let shows = setting(config::BAR_SHOWS);
    let named = shows & config::show::NAMES != 0;
    let (side, y) = (0.56 * bar, strip.center().y);
    let square = |x: f32| Rect::from_center_size(vec2(x + 0.5 * side, y), Vec2::splat(side));
    p.fill(square(strip.min.x + 2.4 * u), 0.3 * side, t.accent);
    let step = side + if named { 6.4 } else { 1.7 } * u;
    let from = if setting(config::BAR_CENTERED) == 1 { strip.center().x - 2.0 * step } else { strip.min.x + 5.6 * u + side };
    for (i, color) in [0x1b8a86, 0x4f5bc4, 0x5e8c3a, 0xb8493f].into_iter().enumerate() {
        let at = square(from + step * i as f32);
        p.fill(at, 0.26 * side, Color::hex(color).lerp(Color::WHITE, 0.12));
        if named {
            p.fill(rect(at.max.x + 0.9 * u, y - 0.45 * u, 4.0 * u, 0.9 * u), 0.45 * u, on.alpha(0.6));
        }
    }
    // The state of the machine, and the time with the date below it.
    let has = |bit: i64| shows & bit != 0;
    let mut x = strip.max.x - 2.4 * u;
    let wide = if has(config::show::SECONDS) { 8.0 } else { 5.6 } * u;
    let rise = if has(config::show::DATE) { 0.9 * u } else { 0.0 };
    p.fill(rect(x - wide, y - rise - 0.55 * u, wide, 1.1 * u), 0.5 * u, on.alpha(0.9));
    if rise > 0.0 {
        p.fill(rect(x - 5.6 * u, y + 0.6 * u, 5.6 * u, 0.8 * u), 0.4 * u, on.alpha(0.5));
    }
    x -= wide + 2.0 * u;
    for bit in [config::show::BATTERY, config::show::SOUND, config::show::NETWORK, config::show::KEYBOARD] {
        if has(bit) {
            p.fill(Rect::from_center_size(vec2(x - 0.8 * u, y), Vec2::splat(1.7 * u)), 0.85 * u, on.alpha(0.6));
            x -= 2.7 * u;
        }
    }
    let round = outline.corners;
    ui.painter().stroke(r, round, 1.0, line);
}

/// The desktop as it is, as a picture that is as wide as this.
pub fn now(ui: &mut Ui, width: f32) -> Rect {
    let r = ui.allocate(vec2(width, (width / SHAPE).round()));
    desk(ui, r, &get);
    let id = ui.name("desk");
    ui.describe(|| AccessNode::new(id, Role::Image, r, tr("The desktop as it is now")));
    r
}

/// One of several choices: a tile as in the first setup, with a picture and its name below it.
/// Without `chosen` it is not a choice but does something.
pub fn choice(ui: &mut Ui, name: &str, chosen: impl Into<Option<bool>>, draw: impl FnOnce(&mut Ui, Rect)) -> bool {
    const IN: f32 = 8.0;
    /// Smaller tiles have no room for the mark. The line around the chosen one is enough there.
    const MARKED: f32 = 200.0;
    let chosen = chosen.into();
    let id = ui.name(("choice", name));
    let width = ui.available_width();
    let marked = width >= MARKED;
    let theme = &ui.ctx.theme;
    let style = if marked { TextStyle::new(theme.body_size + 1.0).weight(Weight::Semibold) } else { theme.body() };
    let label = ui.layout_text(name, &style.max_lines(1), Some(width - if marked { 60.0 } else { 2.0 * IN + 4.0 }));
    let art = ((width - 2.0 * IN) / SHAPE).round().min(168.0);
    let r = ui.allocate_response(id, vec2(width, IN + art + 8.0 + label.size.y + 10.0), Sense::Click);
    ui.focusable(&r);
    if r.hovered {
        ui.ctx.set_cursor(Cursor::Hand);
    }
    wizard::choice(ui, &r, chosen == Some(true), 16.0);
    let a = r.rect;
    draw(ui, rect(a.min.x + IN, a.min.y + IN, width - 2.0 * IN, art));
    let y = a.min.y + IN + art + 8.0;
    if let Some(on) = chosen.filter(|_| marked) {
        wizard::radio(ui, vec2(a.max.x - 23.0, y + 0.5 * label.size.y), on);
    }
    let ink = ui.surface.text();
    ui.painter().text(vec2(a.min.x + if marked { 14.0 } else { 10.0 }, y), &label, ink);
    let round = ui.ctx.theme.corners(16.0, a.size());
    ui.focus_ring(id, a, round);
    ui.describe(|| match chosen {
        Some(on) => AccessNode::new(id, Role::Radio, a, name).selected(on),
        None => AccessNode::new(id, Role::Button, a, name),
    });
    r.clicked
}

/// A setting whose choices are pictures of the desktop with each of them.
pub fn choices(ui: &mut Ui, name: &str, key: usize, words: &[(&str, i64)]) {
    let now = get(key);
    ui.grid(words.len(), 14.0, |ui, i| {
        let (word, value) = &words[i];
        if choice(ui, word, now == *value, |ui, r| desk(ui, r, &with(&[(key, *value)]))) {
            crate::set(name, *value);
        }
    });
}

/// A picture of the desktop as it is, with what changes it next to it, or below it where there is
/// not enough room.
pub fn scene(ui: &mut Ui, beside: impl FnOnce(&mut Ui)) {
    crate::rows::card(ui, |ui| {
        ui.spacing = 0.0;
        ui.space(6.0);
        let full = ui.available_width();
        if full < 500.0 {
            let width = full.min(320.0);
            now(ui, width);
            ui.space(14.0);
            ui.column(full, |ui| {
                ui.spacing = 8.0;
                beside(ui);
            });
        } else {
            let width = (0.48 * full).min(330.0).round();
            ui.row(|ui| {
                ui.spacing = 20.0;
                now(ui, width);
                let rest = ui.available_width();
                ui.column(rest, |ui| {
                    ui.spacing = 8.0;
                    beside(ui);
                });
            });
        }
        ui.space(6.0);
    });
}

/// A look with these settings.
pub fn look(ui: &mut Ui, r: Rect, values: &[(&str, i64)]) {
    let changed: Vec<(usize, i64)> = values.iter().filter_map(|(n, v)| Some((rt::settings::key_of(n)?, *v))).collect();
    let made = |key: usize| {
        // The picture behind the desktop is not a part of a look, and neither is the language.
        let stays = matches!(key, config::WALLPAPER | config::GROUND | config::PICTURE_DIM | config::DESK_ICONS | config::BAR_HIDES | config::LANGUAGE);
        changed.iter().find(|c| c.0 == key).map_or_else(|| if stays { get(key) } else { config::usual(key) }, |c| c.1)
    };
    desk(ui, r, &made);
}

/// What a picture from the system is called.
pub fn name_of(number: i64) -> &'static str {
    match number {
        crate::desktop::OWN => "Your picture",
        config::PLAIN => "Only a color",
        n => usize::try_from(n).ok().and_then(|n| WALLPAPERS.get(n)).copied().unwrap_or("Picture"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_keeps_its_shape() {
        // As wide as its place, or as high.
        assert_eq!(cover(vec2(160.0, 100.0), 1.6).size(), vec2(1.0, 1.0));
        let wide = cover(vec2(320.0, 100.0), 1.6);
        assert!((wide.height() - 0.5).abs() < 1e-5 && wide.width() == 1.0);
        let high = cover(vec2(80.0, 100.0), 1.6);
        assert!((high.width() - 0.5).abs() < 1e-5 && high.height() == 1.0);
        assert!(cover(vec2(10.0, 0.0), 1.6).height().is_finite());
    }

    #[test]
    fn one_setting_can_be_another() {
        let all = with(&[(config::BAR_TOP, 1)]);
        assert_eq!(all(config::BAR_TOP), 1);
    }
}
