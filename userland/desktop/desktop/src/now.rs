//! The sheet about this moment: the month, notifications, and the switches of the machine.

use abi::config;
use alovira::prelude::*;
use alovira::{Key, close_window, icons};

use crate::seam::{BODY, LITTLE, SHEET, SMALL, STRONG, chosen, on_seam, one_line, round, text_at, text_in};
use crate::state::State;
use crate::toast::note;
use crate::{NOW, Want};

const WIDTH: f32 = 400.0;
const HEAD: f32 = 60.0;
const MONTH: f32 = 64.0 + 6.0 * DAY;
const EDGE: f32 = 20.0;
const DAY: f32 = 32.0;
const NOTE: f32 = 80.0;
/// Height of the switches and the volume, which stay at the bottom.
const FOOT: f32 = 248.0;

pub struct Now {
    /// The month that is shown.
    month: Date,
}

impl Now {
    pub fn new() -> Self {
        Self { month: Date::MIN }
    }

    /// Gets ready to be shown. Returns the size that has room for everything.
    pub fn open(&mut self, state: &State) -> (i32, i32) {
        self.month = state.time.date;
        let notes = 48.0 + (state.notes.len() as f32 * NOTE).max(40.0);
        (WIDTH as i32, (HEAD + MONTH + notes + 16.0 + FOOT) as i32)
    }

    pub fn ui(&mut self, ui: &mut Ui, state: &mut State) -> Vec<Want> {
        let mut wants = Vec::new();
        if ui.ctx.input.take_key(Key::Escape) {
            close_window(NOW);
        }
        on_seam(ui, SHEET, |ui| {
            let all = ui.ctx.screen();
            let ink = ui.surface.text();
            let day = state.time.day(&ui.ctx.theme.words.calendar);
            text_at(ui, EDGE, 34.0, all.width() - 2.0 * EDGE, &day, TextStyle::new(21.0).weight(Weight::Bold), ink);
            let view = rect(0.0, HEAD, all.width(), all.height() - HEAD - FOOT);
            ui.at(ui.id().with("what"), view, |ui| {
                Scroll::vertical().height(view.height()).fade(0.0, 16.0).insets(0.0, 12.0).show(ui, |ui| {
                    ui.spacing = 0.0;
                    // On a small screen the month would hide what is new.
                    let news_first = !state.notes.is_empty() && view.height() < MONTH + 48.0 + NOTE;
                    if news_first {
                        notes(ui, state);
                        ui.space(12.0);
                    }
                    self.month(ui, state.time.date);
                    if !news_first {
                        ui.space(12.0);
                        notes(ui, state);
                    }
                });
            });
            let line = ui.surface.separator();
            ui.painter().fill(rect(EDGE, all.height() - FOOT, all.width() - 2.0 * EDGE, 1.0), 0.0, line);
            ui.at(ui.id().with("switches"), rect(EDGE, all.height() - FOOT + 16.0, all.width() - 2.0 * EDGE, FOOT - 24.0), |ui| {
                volume(ui, state);
                switches(ui, state, &mut wants);
            });
        });
        wants
    }

    fn month(&mut self, ui: &mut Ui, today: Date) {
        let words = ui.ctx.theme.words;
        let names = &words.calendar;
        let first = self.month.add_days(1 - i64::from(self.month.day()));
        let weeks = 6;
        let place = ui.allocate(vec2(ui.available_width(), MONTH));
        let (ink, faint, accent) = (ui.surface.text(), ui.surface.secondary(), ui.ctx.theme.accent);
        let title = format!("{} {}", names.months[first.month() as usize - 1], first.year() + names.year_offset);
        text_at(ui, EDGE, place.min.y + 18.0, 220.0, &title, STRONG, ink);
        for (i, icon) in [icons::CHEVRON_LEFT, icons::CHEVRON_RIGHT].into_iter().enumerate() {
            let at = Rect::from_center_size(vec2(place.max.x - EDGE - 48.0 + 34.0 * i as f32, place.min.y + 18.0), Vec2::splat(28.0));
            let r = ui.interact(ui.id().with(("turn", i)), at, Sense::Click).tooltip(ui, names.turn[i]);
            chosen(ui, at, r.hovered, false);
            ui.painter().icon(at.center(), 16.0, icon, ink);
            if r.clicked {
                self.month = first.add_months(if i == 0 { -1 } else { 1 });
            }
        }
        let wide = (place.width() - 2.0 * EDGE) / 7.0;
        for (i, name) in names.weekdays.iter().enumerate() {
            text_in(ui, rect(EDGE + i as f32 * wide, place.min.y + 40.0, wide, 24.0), name, SMALL, faint);
        }
        let shift = i64::from(first.weekday());
        for i in 0..weeks * 7 {
            let day = first.add_days(i as i64 - shift);
            let cell = rect(EDGE + (i % 7) as f32 * wide, place.min.y + 64.0 + (i / 7) as f32 * DAY, wide, DAY);
            let is_today = day == today;
            if is_today {
                ui.painter().fill(Rect::from_center_size(cell.center(), Vec2::splat(28.0)), Corners::Capsule, accent);
            }
            let color = match (is_today, day.month() == first.month()) {
                (true, _) => accent.contrasting(),
                (_, true) => ink,
                _ => ink.alpha(0.28),
            };
            text_in(ui, cell, &day.day().to_string(), if is_today { STRONG } else { BODY }, color);
        }
    }
}

fn notes(ui: &mut Ui, state: &mut State) {
    let head = ui.allocate(vec2(ui.available_width(), 36.0));
    let (ink, faint) = (ui.surface.text(), ui.surface.secondary());
    text_at(ui, EDGE, head.center().y, 220.0, tr("Notifications"), STRONG, ink);
    if state.notes.is_empty() {
        let place = ui.allocate(vec2(ui.available_width(), 40.0));
        text_at(ui, EDGE, place.center().y, place.width(), tr("No notifications"), BODY, faint);
        return;
    }
    let l = one_line(ui, tr("Clear all"), BODY, 160.0);
    let place = rect(head.max.x - EDGE - l.size.x - 12.0, head.min.y + 4.0, l.size.x + 16.0, 28.0);
    let r = ui.interact(ui.id().with("clear"), place, Sense::Click);
    chosen(ui, place, r.hovered, false);
    ui.painter().text_centered(place, &l, ink, 1.0);
    if r.clicked {
        rt::win::clear_notifications(0);
    }
    for n in &state.notes {
        let r = ui.allocate_response(ui.id().with(n.id), vec2(ui.available_width(), NOTE), Sense::Click);
        let at = rect(r.rect.min.x + 12.0, r.rect.min.y + 2.0, r.rect.width() - 24.0, NOTE - 4.0);
        chosen(ui, at, r.hovered, false);
        note(ui, at, n);
        let place = rect(at.max.x - 32.0, at.min.y + 6.0, 26.0, 26.0);
        let close = ui.interact(ui.id().with((n.id, "close")), place, Sense::Click).tooltip(ui, tr("Remove"));
        if r.hovered || close.hovered {
            chosen(ui, place, close.hovered, false);
            ui.painter().icon(place.center(), 14.0, icons::CLOSE, faint);
        }
        if close.clicked {
            rt::win::clear_notifications(n.id);
        } else if r.clicked {
            _ = rt::win::open_notification(n.id);
            close_window(NOW);
        }
    }
}

fn volume(ui: &mut Ui, state: &mut State) {
    let width = ui.available_width();
    ui.row(|ui| {
        ui.spacing = 10.0;
        let place = ui.allocate(vec2(22.0, 32.0));
        let (icon, ink) = (if state.status.volume == 0 || !state.status.has_sound { icons::SPEAKER_MUTE } else { icons::SPEAKER }, ui.surface.text());
        ui.painter().icon(place.center(), 18.0, icon, ink);
        let mut v = state.status.volume as f32;
        let r = ui.add(Slider::new(tr("Volume"), &mut v, 0.0..=100.0).width(width - 78.0));
        if r.changed {
            state.status.volume = v.round() as i64;
            _ = rt::config_set(config::VOLUME, state.status.volume);
        }
        if r.released {
            rt::settings::store("volume", state.status.volume);
            // How loud it is now.
            alovira::sound::play("volume");
        }
        let place = ui.allocate(vec2(36.0, 32.0));
        text_in(ui, place, &state.status.volume.to_string(), STRONG, ink);
    });
    if !state.status.has_sound {
        let faint = ui.surface.secondary();
        ui.text(tr("No audio device found"), &SMALL, faint);
    }
}

fn switches(ui: &mut Ui, state: &mut State, wants: &mut Vec<Want>) {
    const COLUMNS: usize = 4;
    let theme = rt::config_get(config::THEME);
    let effects = rt::config_get(config::EFFECTS) == 1;
    let s = &state.status;
    let layout = &keymap::LAYOUTS[s.keys];
    let all: [(Icon, &str, bool); 8] = [
        (icons::MOON, "Dark mode", theme & 1 != 0),
        (icons::BELL_OFF, "Do not disturb", s.quiet),
        (icons::SPARKLES, "Effects", effects),
        (icons::KEYBOARD, layout.name, s.keys != 0),
        (icons::ETHERNET, "Network", s.online),
        (icons::CAMERA, "Screenshot", false),
        (icons::GEAR, "Settings", false),
        (icons::LOCK, "Lock", false),
    ];
    let set = |name: &str, on: bool| _ = rt::settings::set(name, i64::from(on));
    let start = |name: &str, args: &[&str]| Want::Launch(format!("/sys/apps/{name}"), args.iter().map(|a| (*a).to_owned()).collect());
    let place = ui.available();
    let cell = vec2(place.width() / COLUMNS as f32, 84.0);
    for (i, (icon, name, on)) in all.into_iter().enumerate() {
        let at = place.min + vec2((i % COLUMNS) as f32 * cell.x, 4.0 + (i / COLUMNS) as f32 * cell.y);
        let r = ui.interact(ui.id().with(i), Rect::from_min_size(at, cell), Sense::Click);
        let r = if name == "Network" { r.tooltip(ui, &s.address) } else { r };
        let plate = rect(at.x + 0.5 * cell.x - 32.0, at.y + 4.0, 64.0, 40.0);
        let (ink, accent) = (ui.surface.text(), ui.ctx.theme.accent);
        let fill = if on { accent } else { ui.surface.fill() };
        ui.painter().fill(plate, Corners::Round(round(LITTLE)), fill);
        if r.hovered {
            ui.painter().fill(plate, Corners::Round(round(LITTLE)), ink.alpha(0.1));
        }
        ui.painter().icon(plate.center(), 19.0, icon, if on { accent.contrasting() } else { ink });
        text_in(ui, rect(at.x + 1.0, at.y + 48.0, cell.x - 2.0, 20.0), tr(name), SMALL, ink);
        ui.describe(|| alovira::access::AccessNode::new(r.id, alovira::access::Role::Button, r.rect, tr(name)).selected(on));
        if !r.clicked {
            continue;
        }
        match i {
            0 => _ = rt::settings::set("theme", theme ^ 1),
            1 => set("dnd", !on),
            2 => set("effects", !on),
            3 => crate::state::change_keys(),
            4 => wants.extend([Want::Close(NOW), start("settings", &["network"])]),
            5 => wants.extend([Want::Close(NOW), start("shot", &["--choose"])]),
            6 => wants.extend([Want::Close(NOW), start("settings", &[])]),
            _ => {
                close_window(NOW);
                rt::win::lock_screen();
            }
        }
        state.look_around();
        return;
    }
}
