//! The start page: who uses the computer, what is changed most often, what is still to be done and
//! what was changed last.

use abi::config;
use alovira::access::{AccessNode, Role};
use alovira::prelude::*;
use alovira::{icons, is_thai};

use crate::place::{self, Spot};
use crate::rows::{self, Row};
use crate::system::System;
use crate::undo::Undo;
use crate::{Section, find, get, mini, notes, set};

/// Where a click leads, with the setting that is meant there.
pub type Goal = (Spot, Option<&'static str>);

fn to(section: Section) -> Option<Goal> {
    Some((Spot { section, deep: None }, None))
}

pub fn page(ui: &mut Ui, system: &mut System, undo: &mut Undo, new_version: Option<String>) -> Option<Goal> {
    let mut goal = person(ui, system);
    if let Some(g) = tiles(ui) {
        goal = Some(g);
    }
    if let Some(g) = suggested(ui, system, undo, new_version) {
        goal = Some(g);
    }
    let last = undo.last();
    if !last.is_empty() {
        rows::section(ui, tr("Changed last"), |ui| {
            for l in &last {
                let Some(i) = Section::ALL.iter().position(|s| s.1 == l.section) else { continue };
                let (section, _, page, ..) = Section::ALL[i];
                let (place, color) = place::of(section);
                let row = Row::new(tr(l.title)).help(tr(page)).badge(place.icon, color);
                if ui.keyed((l.section, l.title), |ui| row.door(ui, &when(l.when))).inner {
                    goal = Some(find::way_to(section, Some(l.title)));
                }
            }
        });
    }
    goal
}

/// The time today, or the day.
pub fn when(secs: i64) -> String {
    let now = rt::time::local_secs() as i64;
    let (y, mo, d, h, m, _) = rt::time::civil(secs.max(0) as _);
    if now / 86400 == secs / 86400 {
        format!("{h:02}:{m:02}")
    } else {
        alovira::Date::new(y, mo as u8, d as u8).map_or_else(String::new, |t| format!("{}/{}", t.day(), t.month()))
    }
}

fn person(ui: &mut Ui, system: &mut System) -> Option<Goal> {
    let mut goal = None;
    let (name, face) = system.person.shown(ui.ctx);
    let i = rt::sysinfo();
    rows::card(ui, |ui| {
        ui.spacing = 0.0;
        ui.space(4.0);
        let full = ui.available_width();
        let wide = if full < 420.0 { 0.0 } else { 176.0 };
        let lines = ui.ctx.theme.title_size * 1.5 + ui.ctx.theme.body_size * 3.2;
        let height = lines.max(if wide > 0.0 { wide / mini::SHAPE } else { 72.0 }).round();
        let r = ui.allocate(vec2(full, height));
        let id = ui.name("person");
        let who = ui.interact(id, rect(r.min.x, r.min.y, full - wide - 16.0, height), Sense::Click);
        ui.focusable(&who);
        ui.at(id.with("avatar"), rect(r.min.x, r.center().y - 32.0, 64.0, 64.0), |ui| {
            let avatar = Avatar::new(name.as_str()).diameter(64.0);
            ui.add(match face {
                Some(i) => avatar.image(i),
                None => avatar,
            });
        });
        let room = Some((full - wide - 96.0).max(60.0));
        let big = TextStyle::new(ui.ctx.theme.title_size).weight(Weight::Bold).max_lines(1);
        let title = ui.layout_text(&name, &big, room);
        let about = format!(
            "Ochre OS {}  ·  {} {}  ·  {}",
            crate::system::word(&i.version).trim_start_matches("Ochre "),
            i.ncpu,
            tr("cores"),
            alovira::files::size(i.total_mem)
        );
        let about = ui.layout_text(&about, &ui.ctx.theme.body().max_lines(2), room);
        let (ink, quiet) = (ui.surface.text(), ui.surface.secondary());
        let y = r.center().y - 0.5 * (title.size.y + 4.0 + about.size.y);
        ui.painter().text(vec2(r.min.x + 80.0, y), &title, ink);
        ui.painter().text(vec2(r.min.x + 80.0, y + title.size.y + 4.0), &about, quiet);
        ui.focus_ring(id, who.rect, 10.0);
        ui.describe(|| AccessNode::new(id, Role::Button, who.rect, name.as_str()).value(tr("Account and lock")));
        if who.hovered {
            ui.ctx.set_cursor(Cursor::Hand);
        }
        if who.clicked {
            goal = to(Section::Account);
        }
        if wide > 0.0 {
            let place = rect(r.max.x - wide, r.center().y - 0.5 * wide / mini::SHAPE, wide, wide / mini::SHAPE);
            let p = ui.interact(id.with("desk"), place, Sense::Click);
            ui.focusable(&p);
            mini::desk(ui, place, &get);
            let round = ui.ctx.theme.corners(8.0, place.size());
            ui.focus_ring(p.id, place, round);
            ui.describe(|| AccessNode::new(p.id, Role::Button, place, tr("Personalize")));
            if p.hovered {
                ui.ctx.set_cursor(Cursor::Hand);
            }
            if p.clicked {
                goal = to(Section::Look);
            }
        }
        ui.space(4.0);
    });
    goal
}

/// What is not done yet. It can be put away for good.
fn suggested(ui: &mut Ui, system: &mut System, undo: &mut Undo, new_version: Option<String>) -> Option<Goal> {
    let mut all = Vec::new();
    if let Some(v) = new_version {
        let title = tr("Ochre OS {version} is there").replace("{version}", &v);
        all.push(("", icons::REFRESH, title, tr("See what is new and install it when it suits you.").to_owned(), "See", Section::Updates, None));
    }
    if let Some((used, whole)) = system.fullest() {
        all.push((
            "",
            icons::DRIVE,
            tr("A disk is nearly full").to_owned(),
            tr("{free} are left.").replace("{free}", &alovira::files::size(whole - used)),
            "See",
            Section::Storage,
            None,
        ));
    }
    if !undo.is_done("password") {
        let text = tr("Without one, everybody who sits here can use this computer.").to_owned();
        all.push(("password", icons::LOCK, tr("Is there a password?").to_owned(), text, "Set one", Section::Account, Some("Password")));
    }
    if !undo.is_done("backup") {
        let text = tr("One file brings all settings back, or to a new computer.").to_owned();
        all.push(("backup", icons::SAVE, tr("Keep a copy of your settings").to_owned(), text, "Save", Section::Backup, None));
    }
    if all.is_empty() {
        return None;
    }
    let mut goal = None;
    rows::section(ui, tr("Suggested"), |ui| {
        for (key, icon, title, text, button, section, setting) in all {
            Row::new(&title).help(&text).badge(icon, place::of(section).1).show(ui, |ui| {
                if ui.add(Button::new(tr(button)).small()).clicked {
                    goal = Some(find::way_to(section, setting));
                }
                if !key.is_empty() && ui.add(Button::icon_only(icons::CLOSE).plain().small()).tooltip(ui, tr("Do not suggest it again")).clicked {
                    crate::undo::done(key, true);
                    undo.look_again();
                    ui.ctx.request_repaint();
                }
            });
        }
    });
    goal
}

/// What people change most often, without going to a page.
fn tiles(ui: &mut Ui) -> Option<Goal> {
    let mut goal = None;
    let width = ui.available_width();
    let least = 180.0 * (ui.ctx.theme.body_size / 13.0).max(1.0);
    let columns = (((width + 12.0) / (least + 12.0)) as usize).clamp(1, 3);
    let spacing = std::mem::replace(&mut ui.spacing, 12.0);
    for line in 0..6_usize.div_ceil(columns) {
        ui.grid(columns, 12.0, |ui, i| {
            let clicked = match line * columns + i {
                0 => {
                    let (_, state) = crate::system::network_state();
                    tile(ui, Section::Network, "Network", &state, |ui, r| {
                        let n = rt::net::info();
                        let text = if n.has_ip != 0 { rt::net::fmt_ip(n.ip) } else { "—".into() };
                        let l = ui.layout_text(&text, &ui.ctx.theme.body().max_lines(1), Some(r.width()));
                        let ink = ui.surface.secondary();
                        ui.painter().text(vec2(r.min.x, r.center().y - 0.5 * l.size.y), &l, ink);
                    })
                }
                1 => slider(ui, Section::Sound, "Volume", "volume", config::VOLUME, (0, 100), 1),
                2 => {
                    let clicked = slider(ui, Section::Display, "Brightness", "brightness", config::BRIGHTNESS, (30, 100), 5);
                    warm(ui) || clicked
                }
                3 => {
                    let mut dark = get(config::THEME) & 1 != 0;
                    let state = tr(if dark { "Dark" } else { "Light" });
                    on_off(ui, (Section::Look, icons::MOON), "Dark mode", state, &mut dark, |on| set("theme", get(config::THEME) & !1 | i64::from(on)))
                }
                4 => {
                    let mut quiet = get(config::DND) != 0;
                    let state = tr(if quiet { "On" } else { "Off" });
                    on_off(ui, (Section::Notifications, icons::BELL_OFF), "Do not disturb", state, &mut quiet, |on| set("dnd", i64::from(on)))
                }
                5 => {
                    let state = format!("{}: {}", tr("Keyboard"), keymap::LAYOUTS[(get(config::KBD_LAYOUT) as usize).min(keymap::LAYOUTS.len() - 1)].name);
                    tile(ui, Section::Time, "Language", &state, |ui, r| {
                        let mut thai = usize::from(is_thai());
                        if ui.add(Segmented::new(&mut thai, &["English", "ไทย"]).width(r.width())).changed {
                            set("language", thai as i64);
                        }
                    })
                }
                _ => return,
            };
            if clicked {
                let sections = [Section::Network, Section::Sound, Section::Display, Section::Look, Section::Notifications, Section::Time];
                goal = to(sections[line * columns + i]);
            }
        });
    }
    ui.spacing = spacing;
    goal
}

/// The switch for warm colors, in the upper right corner of the tile above. Never what opens the page.
fn warm(ui: &mut Ui) -> bool {
    const USUAL: i64 = 50;
    let on = get(config::NIGHT_LIGHT) > 0;
    let end = vec2(ui.area().min.x + ui.area().width(), ui.area().min.y);
    let (id, name) = (ui.name("warm"), tr("Warm colors"));
    let place = rect(end.x - 42.0, end.y + 12.0, 30.0, 30.0);
    let r = ui.interact(id, place, Sense::Click).tooltip(ui, name);
    ui.focusable(&r);
    let round = ui.ctx.theme.corners(9.0, place.size());
    let color = Color::hex(0xe08a1e);
    let (fill, ink) = if on { (color.alpha(0.2), color) } else { (if r.hovered { ui.surface.fill() } else { Color::TRANSPARENT }, ui.surface.tertiary()) };
    ui.painter().fill(place, round, fill);
    ui.painter().icon(place.center(), 17.0, icons::LAMP, ink);
    ui.focus_ring(id, place, round);
    ui.describe(|| AccessNode::new(id, Role::Switch, place, name).toggled(on));
    if r.clicked {
        set("night_light", if on { 0 } else { USUAL });
    }
    false
}

fn slider(ui: &mut Ui, section: Section, title: &'static str, name: &str, key: usize, range: (i64, i64), step: i64) -> bool {
    let state = format!("{}%", get(key));
    tile(ui, section, title, &state, |ui, r| {
        crate::slider(ui, tr(title), name, key, range, step, r.width());
    })
}

fn on_off(ui: &mut Ui, (section, icon): (Section, Icon), title: &'static str, state: &str, on: &mut bool, change: impl FnOnce(bool)) -> bool {
    tile_of(ui, icon, place::of(section).1, title, "", |ui, r| {
        let l = ui.layout_text(state, &ui.ctx.theme.body().max_lines(1), Some(r.width() - 70.0));
        let ink = ui.surface.secondary();
        ui.painter().text(vec2(r.min.x, r.center().y - 0.5 * l.size.y), &l, ink);
        ui.at(ui.id().with("switch"), rect(r.max.x - 60.0, r.min.y, 60.0, r.height()), |ui| {
            if rows::toggle(ui, tr(title), on).changed {
                change(*on);
            }
        });
    })
}

fn tile(ui: &mut Ui, section: Section, title: &'static str, state: &str, control: impl FnOnce(&mut Ui, Rect)) -> bool {
    let (place, color) = place::of(section);
    tile_of(ui, place.icon, color, title, state, control)
}

/// A card with an icon, what it is and how it is, and one control below. A click next to the control
/// opens the page.
fn tile_of(ui: &mut Ui, icon: Icon, color: Color, title: &'static str, state: &str, control: impl FnOnce(&mut Ui, Rect)) -> bool {
    let id = ui.name(("tile", title));
    let control_height = ui.ctx.theme.control_height;
    let width = ui.available_width();
    let strong = TextStyle::new(ui.ctx.theme.body_size).weight(Weight::Semibold).max_lines(1);
    let room = Some((width - 66.0).max(40.0));
    let name = ui.layout_text(tr(title), &strong, room);
    let below = ui.layout_text(state, &ui.ctx.theme.caption().max_lines(1), room);
    let words = name.size.y + if state.is_empty() { 0.0 } else { below.size.y };
    let head = (name.size.y + below.size.y).max(30.0);
    let r = ui.allocate_response(id, vec2(width, 12.0 + head + 10.0 + control_height + 10.0), Sense::Click);
    ui.focusable(&r);
    let round = ui.ctx.theme.corners(16.0, r.rect.size());
    let (ink, quiet) = (ui.surface.text(), ui.surface.secondary());
    alovira::wizard::choice(ui, &r, false, 16.0);
    if r.hovered {
        ui.ctx.set_cursor(Cursor::Hand);
    }
    let top = r.rect.min.y + 12.0;
    rows::badge(ui, vec2(r.rect.min.x + 29.0, top + 0.5 * head), 30.0, icon, color);
    let y = top + 0.5 * (head - words);
    ui.painter().text(vec2(r.rect.min.x + 54.0, y), &name, ink);
    ui.painter().text(vec2(r.rect.min.x + 54.0, y + name.size.y), &below, quiet);
    ui.focus_ring(id, r.rect, round);
    ui.describe(|| AccessNode::new(id, Role::Button, r.rect, tr(title)).value(state));
    let at = rect(r.rect.min.x + 14.0, top + head + 10.0, width - 28.0, control_height);
    ui.at(id.with("control"), at, |ui| control(ui, at));
    r.clicked
}

/// Whether the search can show the switch of this setting: draws it.
pub fn switch_of(ui: &mut Ui, section: Section, title: &'static str) {
    let Some(name) = notes::switched(section, title) else { return };
    let Some(key) = rt::settings::key_of(name) else { return };
    let mut on = get(key) != 0;
    if rows::toggle(ui, tr(title), &mut on).changed {
        set(name, i64::from(on));
    }
}
