//! The bar: the programs in use and pinned ones, the state of the machine and the time.

use std::collections::HashMap;

use abi::{WinInfo, config, win};
use alovira::prelude::*;
use alovira::{close_window, handle_of, icons, program_icon, redraw};

use crate::menu::Line;
use crate::seam::{SMALL, STRONG, on_bar, on_seam, one_line, round, text_in};
use crate::state::State;
use crate::{MENU, NOW, START, TIP, WINDOWS, Want};

/// Width of the button for the programs.
const HEAD: f32 = 60.0;
/// Seconds until the name of something shows.
const REST: f64 = 0.45;

/// How often a jump goes up and down, and for how long.
const JUMPS: f64 = 2.0;
const JUMP_TIME: f64 = 0.7;

/// Sizes that go with the height of the bar.
#[derive(Clone, Copy, Default)]
struct Sizes {
    height: f32,
    icon: f32,
    /// What is behind a program or a button.
    plate: f32,
}

impl Sizes {
    fn now() -> Self {
        let height = crate::bar_height() as f32;
        Self { height, icon: height - 20.0, plate: height - 10.0 }
    }
}

#[derive(Default)]
pub struct Bar {
    s: Sizes,
    said_ready: bool,
    /// What the pointer rests on: its name, the middle of it and since when.
    under: Option<(String, f32, f64)>,
    tip: String,
    /// Programs that were just started, and when.
    jumping: HashMap<String, f64>,
    /// Where windows go when they are minimized.
    places: HashMap<u32, abi::Rect>,
    /// The program under the pointer.
    hovered: Option<String>,
    middle: bool,
}

impl Bar {
    /// Starts another window of what is under the pointer.
    pub fn middle_click(&mut self) {
        self.middle = self.hovered.is_some();
    }

    pub fn ui(&mut self, ui: &mut Ui, state: &mut State) -> Vec<Want> {
        if !self.said_ready {
            self.said_ready = true;
            rt::println!("desktop: ready");
        }
        self.s = Sizes::now();
        let mut wants = Vec::new();
        let mut under = None;
        on_bar(ui, |ui| {
            self.head(ui, &mut under, &mut wants);
            let all = ui.ctx.screen();
            let end = self.end(ui, state, &mut under, &mut wants);
            self.programs(ui, rect(HEAD, 0.0, all.width() - HEAD - end, self.s.height), state, &mut under, &mut wants);
        });
        self.name_what_is_under(ui, under);
        wants
    }

    fn head(&mut self, ui: &mut Ui, under: &mut Option<(String, f32)>, wants: &mut Vec<Want>) {
        let (id, height) = (ui.id().with("apps"), self.s.height);
        let r = ui.interact(id, rect(0.0, 0.0, HEAD, height), Sense::Click);
        let open = handle_of(START).is_some();
        let plate = Rect::from_center_size(r.rect.center(), Vec2::splat(self.s.plate));
        crate::seam::chosen(ui, plate, r.hovered, open);
        let size = if r.held { self.s.icon - 8.0 } else { self.s.icon - 4.0 };
        if let Some(logo) = program_icon(ui.ctx, "logo", 32.0) {
            ui.painter().image(Rect::from_center_size(plate.center(), Vec2::splat(size)), 0.0, logo);
        }
        if r.hovered && !open {
            *under = Some((tr("Apps").into(), plate.center().x));
        }
        if r.clicked {
            wants.push(Want::Toggle(START));
        }
        let line = ui.surface.separator();
        ui.painter().fill(rect(HEAD - 1.0, 0.25 * height, 1.0, 0.5 * height), 0.0, line);
    }

    /// Pinned programs, and after them others that have a window.
    fn programs(&mut self, ui: &mut Ui, place: Rect, state: &State, under: &mut Option<(String, f32)>, wants: &mut Vec<Want>) {
        let mut names: Vec<String> = state.pins.iter().filter(|p| state.app(p).is_some()).cloned().collect();
        // The oldest window first, so that nothing moves when another one is used.
        let mut open: Vec<&WinInfo> = state.windows.iter().collect();
        open.sort_by_key(|w| w.id);
        for w in &open {
            if !names.iter().any(|n| n == w.app()) {
                names.push(w.app().into());
            }
        }
        let Sizes { height, icon, plate } = self.s;
        let named = shows(config::show::NAMES);
        let cell = ((place.width() - 8.0) / names.len().max(1) as f32).clamp(plate - 2.0, if named { plate + 110.0 } else { plate + 6.0 });
        // In the middle of the screen, as far as there is room for that.
        let centered = 0.5 * (ui.ctx.screen().width() - cell * names.len() as f32) - place.min.x;
        let before = if rt::config_get(config::BAR_CENTERED) == 1 { centered.min(place.width() - cell * names.len() as f32 - 8.0) } else { 0.0 };
        self.hovered = None;
        let mut places = HashMap::new();
        ui.at(ui.id().with("programs"), place, |ui| {
            // Where there are too many of them, the wheel moves them.
            Scroll::horizontal().width(place.width()).show(ui, |ui| {
                ui.endless_row(|ui| {
                    ui.spacing = 0.0;
                    ui.space(before.max(4.0));
                    for name in &names {
                        let mine: Vec<&WinInfo> = open.iter().copied().filter(|w| w.app() == name).collect();
                        let id = ui.name(("program", name));
                        let r = ui.allocate_response(id, vec2(cell, height), Sense::Click);
                        self.program(ui, &r, name, &mine, state);
                        let middle = if named { vec2(r.rect.min.x + 0.5 * plate + 3.0, r.rect.center().y) } else { r.rect.center() };
                        let at = Rect::from_center_size(middle, Vec2::splat(icon)).translate(vec2(0.0, top()));
                        for w in &mine {
                            places.insert(w.id, abi::Rect::new(at.min.x as i32, at.min.y as i32, icon as i32, icon as i32));
                        }
                        if r.hovered {
                            *under = Some((state.title_of(name), r.rect.center().x));
                            self.hovered = Some(name.clone());
                        }
                        if r.clicked {
                            self.click(ui, name, &mine, state, wants);
                        }
                        if r.secondary_clicked {
                            let at = (r.rect.min.x as i32, if crate::bar_is_at_top() { 0 } else { top() as i32 });
                            wants.push(Want::Menu(at, menu_of(name, &mine, state)));
                        }
                    }
                })
            });
        });
        if std::mem::take(&mut self.middle)
            && let Some(name) = self.hovered.clone()
        {
            self.launch(ui, &name, state, wants);
        }
        for (id, r) in &places {
            if self.places.get(id) != Some(r) {
                rt::win::set_icon_place(*id, *r);
            }
        }
        self.places = places;
    }

    fn program(&mut self, ui: &mut Ui, r: &Response, name: &str, mine: &[&WinInfo], state: &State) {
        let focused = mine.iter().any(|w| w.focused != 0);
        let Sizes { height, icon: full, plate } = self.s;
        // With its name, the icon is at the left. Only where there is room for some letters.
        let room = r.rect.width() - plate - 14.0;
        let named = shows(config::show::NAMES) && room > 24.0;
        let whole = if named { r.rect.expand2(vec2(-3.0, -0.5 * (height - plate))) } else { Rect::from_center_size(r.rect.center(), Vec2::splat(plate)) };
        crate::seam::chosen(ui, whole, r.hovered, focused);
        let plate = Rect::from_min_size(whole.min, Vec2::splat(plate));
        if named {
            let ink = ui.surface.text();
            crate::seam::text_at(ui, plate.max.x + 2.0, plate.center().y, room, &state.title_of(name), SMALL.weight(Weight::Medium), ink);
        }
        let rise = self.jump(ui, name, !mine.is_empty());
        let size = if r.held { full - 4.0 } else { full };
        // Other layers need more room.
        let up = rise + 2.0 * mine.len().min(3) as f32;
        let down = if crate::bar_is_at_top() { -1.0 } else { 1.0 };
        let at = Rect::from_center_size(plate.center() - vec2(0.0, up * down), Vec2::splat(size));
        // One that runs from a file elsewhere has its icon there.
        let file =
            if state.app(name).is_none() { mine.first().and_then(|w| rt::app::program_file(w.pid)).filter(|f| archive::app::stem(f).is_some()) } else { None };
        if let Some(icon) = program_icon(ui.ctx, file.as_deref().unwrap_or(name), full) {
            ui.painter().image(at, 0.0, icon);
        }
        // One layer for each window, like those in the ground.
        let (accent, ink) = (ui.ctx.theme.accent, ui.surface.text());
        for (i, w) in mine.iter().take(3).enumerate() {
            let from_edge = 4.0 * i as f32;
            let y = if crate::bar_is_at_top() { from_edge } else { height - 3.0 - from_edge };
            let layer = rect(plate.center().x - 13.0, y, 26.0, 3.0);
            let color = if w.focused != 0 { accent } else { ink.alpha(if w.minimized != 0 { 0.25 } else { 0.55 }) };
            ui.painter().fill(layer, Corners::Capsule, color);
        }
        ui.describe(|| alovira::access::AccessNode::new(r.id, alovira::access::Role::Button, r.rect, state.title_of(name)));
    }

    /// How high a program is that was just started.
    fn jump(&mut self, ui: &mut Ui, name: &str, has_window: bool) -> f32 {
        let Some(since) = self.jumping.get(name) else { return 0.0 };
        let t = (ui.ctx.time() - since) / JUMP_TIME;
        if t >= 1.0 || (has_window && t > 0.5) || ui.ctx.theme.reduce_motion {
            self.jumping.remove(name);
            return 0.0;
        }
        ui.ctx.request_repaint();
        (8.0 * (1.0 - t) * (t * JUMPS * std::f64::consts::PI).sin().abs()) as f32
    }

    fn launch(&mut self, ui: &mut Ui, name: &str, state: &State, wants: &mut Vec<Want>) {
        let path = state.app(name).map_or_else(|| format!("/sys/apps/{name}"), |a| a.path.clone());
        self.jumping.insert(name.into(), ui.ctx.time());
        ui.ctx.request_repaint();
        wants.push(Want::Launch(path, Vec::new()));
    }

    /// Starts a program that has no window, else goes to its next window, or away from its only one.
    fn click(&mut self, ui: &mut Ui, name: &str, mine: &[&WinInfo], state: &State, wants: &mut Vec<Want>) {
        let focused = mine.iter().position(|w| w.focused != 0);
        match (mine.len(), focused) {
            (0, _) => self.launch(ui, name, state, wants),
            (1, Some(_)) => wants.push(Want::Window(abi::wm::MINIMIZE, mine[0].id)),
            (n, Some(i)) => wants.push(Want::Window(abi::wm::ACTIVATE, mine[(i + 1) % n].id)),
            (_, None) => {
                // The one that was used last.
                if let Some(w) = state.windows.iter().find(|w| w.app() == name) {
                    wants.push(Want::Window(abi::wm::ACTIVATE, w.id));
                }
            }
        }
    }

    /// The state of the machine and the time, which open the sheet for them. Returns its width.
    fn end(&mut self, ui: &mut Ui, state: &State, under: &mut Option<(String, f32)>, wants: &mut Vec<Want>) -> f32 {
        let (all, height) = (ui.ctx.screen(), self.s.height);
        let s = &state.status;
        let (text, faint) = (ui.surface.text(), ui.surface.secondary());
        let mut time = format!("{}:{}", state.time.hour(), state.time.minute());
        if shows(config::show::SECONDS) {
            let now = rt::time::local_secs();
            time = format!("{time}:{:02}", now % 60);
            ui.ctx.request_repaint_after(std::time::Duration::from_millis(1000 - rt::time::now_ms() % 1000));
        }
        let time = one_line(ui, &time, TextStyle::new(17.0).weight(Weight::Bold), 120.0);
        let dated = shows(config::show::DATE);
        let names = &ui.ctx.theme.words.calendar;
        let day = format!("{} {}", state.time.date.day(), names.short_months[state.time.date.month() as usize - 1]);
        let day = one_line(ui, &day, SMALL, 120.0);
        let clock = if dated { time.size.x.max(day.size.x) } else { time.size.x };
        let battery = s
            .battery
            .filter(|_| shows(config::show::BATTERY))
            .map(|(percent, charging)| (format!("{percent}%{}", if charging { "+" } else { "" }), percent < 15 && !charging));
        let charge = if battery.is_some() { 42.0 } else { 0.0 };
        let (net, loud) = (shows(config::show::NETWORK), shows(config::show::SOUND));
        let signs = 26.0 * (u8::from(net) + u8::from(loud)) as f32;
        let button = 14.0 + signs + charge + clock + 26.0;
        let id = ui.id().with("end");

        let r = ui.interact(id, rect(all.max.x - button, 0.0, button, height), Sense::Click);
        let open = handle_of(NOW).is_some();
        crate::seam::chosen(ui, r.rect.expand2(vec2(-5.0, -5.0)), r.hovered, open);
        if r.hovered && !open {
            let day = state.time.day(&ui.ctx.theme.words.calendar);
            *under = Some((day, r.rect.center().x));
        }
        if r.clicked {
            wants.push(Want::Toggle(NOW));
        }
        let middle = 0.5 * height;
        let mut x = r.rect.min.x + 24.0;
        let sound = if s.volume == 0 || !s.has_sound { icons::SPEAKER_MUTE } else { icons::SPEAKER };
        let mut p = ui.painter();
        if net {
            p.icon(vec2(x, middle), 17.0, icons::ETHERNET, if s.online { text } else { text.alpha(0.3) });
            x += 26.0;
        }
        if loud {
            p.icon(vec2(x, middle), 17.0, sound, text);
            x += 26.0;
        }
        x -= 8.0;
        if let Some((percent, low)) = battery {
            text_in(
                ui,
                rect(x, 0.0, charge, height),
                &percent,
                SMALL,
                if low { Color::hex(if ui.ctx.theme.dark { 0xff8a80 } else { 0xc62828 }) } else { text },
            );
            x += charge;
        }
        let place = rect(x, 0.0, clock, height);
        let mut p = ui.painter();
        // Both lines as one block in the middle.
        let block = if dated { 0.5 * (time.size.y + day.size.y) - 2.0 } else { 0.5 * time.size.y };
        p.text(vec2(place.max.x - time.size.x, middle - block), &time, text);
        if dated {
            p.text(vec2(place.max.x - day.size.x, middle + block - day.size.y), &day, faint);
        }
        // Something new, or that nothing new is shown.
        let corner = vec2(all.max.x - 14.0, middle - 9.0);
        if s.quiet {
            p.icon(corner, 12.0, icons::BELL_OFF, faint);
        } else if !state.notes.is_empty() {
            let accent = ui.ctx.theme.accent;
            ui.painter().fill(Rect::from_center_size(corner, Vec2::splat(7.0)), Corners::Capsule, accent);
        }

        if !shows(config::show::KEYBOARD) {
            return button;
        }
        // The language of the keyboard, which a click changes.
        let keys = ui.interact(id.with("keys"), rect(all.max.x - button - 46.0, 0.0, 46.0, height), Sense::Click);
        let plate = Rect::from_center_size(keys.rect.center(), vec2(34.0, 22.0));
        if keys.hovered {
            let fill = ui.surface.fill();
            ui.painter().fill(plate, Corners::Round(round(7.0)), fill);
            *under = Some((tr("Keyboard").into(), plate.center().x));
        }
        ui.painter().stroke(plate, Corners::Round(round(7.0)), 1.0, faint);
        text_in(ui, plate, if s.thai_keys { "ไทย" } else { "EN" }, SMALL.weight(Weight::Semibold), text);
        if keys.clicked {
            _ = rt::config_set(config::KBD_LAYOUT, i64::from(!s.thai_keys));
        }
        button + 46.0
    }

    /// Opens the little window with the name of what is under the pointer.
    fn name_what_is_under(&mut self, ui: &mut Ui, under: Option<(String, f32)>) {
        let now = ui.ctx.time();
        // It would lie on top of what is open.
        let busy = [MENU, START, NOW, WINDOWS].into_iter().any(|w| handle_of(w).is_some());
        let Some((name, x)) = under.filter(|_| !ui.ctx.input.down && !busy) else {
            if self.under.take().is_some() {
                close_window(TIP);
            }
            return;
        };
        let shown = handle_of(TIP).is_some();
        if self.under.as_ref().is_none_or(|u| u.0 != name) {
            // The next name comes at once.
            let since = if shown { now - REST } else { now };
            if shown {
                close_window(TIP);
            }
            self.under = Some((name.clone(), x, since));
        }
        let Some((_, _, since)) = self.under else { return };
        if now - since < REST {
            ui.ctx.request_repaint_after(std::time::Duration::from_secs_f64(REST - (now - since)));
        } else if !shown || self.tip != name {
            let width = one_line(ui, &name, STRONG, 300.0).size.x + 24.0;
            let last = ui.ctx.screen().width() - width - 8.0;
            let place = abi::Rect::new(
                (x - 0.5 * width).min(last).max(8.0) as i32,
                if crate::bar_is_at_top() { crate::bar_height() + 8 } else { top() as i32 - 40 },
                width.ceil() as i32,
                32,
            );
            self.tip = name;
            crate::part("Name", place, win::TOPMOST | win::NO_FOCUS).open(TIP);
            redraw(TIP);
        }
    }

    pub fn tip(&mut self, ui: &mut Ui) -> Vec<Want> {
        on_seam(ui, 10.0, |ui| {
            let (all, ink) = (ui.ctx.screen(), ui.surface.text());
            text_in(ui, all, &self.tip, STRONG, ink);
        });
        Vec::new()
    }
}

/// Where the bar is on the screen.
fn top() -> f32 {
    crate::bar_top() as f32
}

/// Whether the settings want something of [`config::show`] in the bar.
fn shows(what: i64) -> bool {
    rt::config_get(config::BAR_SHOWS) & what != 0
}

fn menu_of(name: &str, mine: &[&WinInfo], state: &State) -> Vec<Line> {
    let mut lines = Vec::new();
    for w in mine {
        lines.push(Line::new(w.title(), Want::Window(abi::wm::ACTIVATE, w.id)).checked(w.focused != 0));
    }
    if !mine.is_empty() {
        lines.push(Line::gap());
    }
    if let Some(app) = state.app(name) {
        let title = if mine.is_empty() { tr("Open") } else { tr("New window") };
        lines.push(Line::new(title, Want::Launch(app.path.clone(), Vec::new())).icon(icons::PLUS));
        let pinned = state.pins.iter().any(|p| p == name);
        let (title, icon) = if pinned { (tr("Unpin from the bar"), icons::PIN_OFF) } else { (tr("Pin to the bar"), icons::PIN) };
        lines.push(Line::new(title, Want::Pin(name.into(), !pinned)).icon(icon));
    }
    if !mine.is_empty() {
        lines.push(Line::gap());
        let title = if mine.len() == 1 { tr("Close") } else { tr("Close all") };
        let mut close = Line::new(title, Want::Window(abi::wm::CLOSE, mine[0].id)).icon(icons::CLOSE);
        for w in &mine[1..] {
            close = close.and(Want::Window(abi::wm::CLOSE, w.id));
        }
        lines.push(close);
    }
    lines
}
