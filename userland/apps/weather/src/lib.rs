//! Weather: now, the next hours and a week, for the cities that the user keeps in
//! `/home/.weather/cities`. The last answers stay next to that file, for when there is no network.
//! The forecast and the names of the places come from Open-Meteo.
//!
//! From a terminal: `weather --search WORDS`, `weather --now WORDS`. `--from ADDRESS` before that
//! asks another server.

mod data;
mod net;

use std::collections::HashMap;

use alovira::prelude::*;
use alovira::{Key, icons, kit};
use notepad::parts::{Row, more, tool};
use notes::keep::Kept;

use data::{City, Forecast, HOURS, MOST_CITIES, Sky, degrees_text, sky};
use net::{Job, Servers, now};

const FOLDER: &str = "/home/.weather";
const TICK: u32 = 1;
/// An answer older than this many seconds is asked for again.
const FRESH: u64 = 30 * 60;
/// Requests at the same time.
const AT_ONCE: usize = 3;

type Place = (i32, i32);

fn log(s: &str) {
    rt::log(&format!("weather: {s}"));
}

fn place(c: &City) -> Place {
    (c.lat, c.lon)
}

struct Weather {
    kept: Kept<data::Kept>,
    picked: usize,
    servers: Servers,
    last: HashMap<Place, Forecast>,
    /// Why the last question got no answer.
    wrong: HashMap<Place, String>,
    /// When a city was asked about last, so that a server that is gone is not asked all the time.
    asked: HashMap<Place, u64>,
    loads: Vec<(City, Job<Result<(Forecast, String), String>>)>,
    words: String,
    searching: bool,
    find_now: bool,
    typing: bool,
    search: Option<Job<Result<Vec<City>, String>>>,
    found: Option<Result<Vec<City>, String>>,
}

impl Weather {
    fn new(servers: Servers) -> Self {
        _ = std::fs::create_dir_all(FOLDER);
        let kept = Kept::new("weather", &format!("{FOLDER}/cities"), data::read, data::write);
        log(&format!("ready with {} cities", kept.now.cities.len()));
        let mut last = HashMap::new();
        for c in &kept.now.cities {
            let file = std::fs::read_to_string(format!("{FOLDER}/{}", c.file()));
            if let Some(f) = file.ok().and_then(|f| data::from_file(&f)) {
                last.insert(place(c), f);
            }
        }
        Self {
            kept,
            picked: 0,
            servers,
            last,
            wrong: HashMap::new(),
            asked: HashMap::new(),
            loads: Vec::new(),
            words: String::new(),
            searching: false,
            find_now: false,
            typing: false,
            search: None,
            found: None,
        }
    }

    fn city(&self) -> Option<&City> {
        self.kept.now.cities.get(self.picked)
    }

    fn is_loading(&self, c: &City) -> bool {
        self.loads.iter().any(|l| l.0.is_at(c))
    }

    /// Asks for what is old, the shown city first.
    fn ask(&mut self) {
        let t = now();
        let old = |c: &&City| {
            let newest = self.last.get(&place(c)).map_or(0, |f| f.at).max(self.asked.get(&place(c)).copied().unwrap_or(0));
            // The clock may have been set back.
            t.abs_diff(newest) >= FRESH && !self.is_loading(c)
        };
        let want: Vec<City> = self.city().into_iter().chain(&self.kept.now.cities).filter(old).cloned().collect();
        for c in want {
            if self.loads.len() < AT_ONCE && !self.is_loading(&c) {
                self.asked.insert(place(&c), t);
                let (servers, city) = (self.servers.clone(), c.clone());
                self.loads.push((c, Job::start(move || net::forecast(&servers, &city))));
            }
        }
    }

    fn refresh(&mut self) {
        if let Some(p) = self.city().map(place) {
            self.asked.remove(&p);
            if let Some(f) = self.last.get_mut(&p) {
                // Shown as before, but asked for again.
                let at = f.at;
                f.at = 0;
                self.ask();
                if let Some(f) = self.last.get_mut(&p) {
                    f.at = at;
                }
            } else {
                self.ask();
            }
        }
    }

    fn news(&mut self) {
        let mut done = Vec::new();
        self.loads.retain(|(c, job)| match job.take() {
            Ok(r) => {
                done.push((c.clone(), r.unwrap_or_else(|| Err(String::new()))));
                false
            }
            Err(()) => true,
        });
        for (c, r) in done {
            // It may have been removed in the meantime.
            if !self.kept.now.cities.iter().any(|k| k.is_at(&c)) {
                continue;
            }
            match r {
                Ok((f, answer)) => {
                    log(&format!("{} days", f.days.len()));
                    // Without the file there is only nothing to show without a network.
                    _ = std::fs::write(format!("{FOLDER}/{}", c.file()), data::to_file(&answer, f.at));
                    self.wrong.remove(&place(&c));
                    self.last.insert(place(&c), f);
                }
                Err(e) => {
                    log("no answer");
                    self.wrong.insert(place(&c), e);
                }
            }
        }
        if let Some(Ok(r)) = self.search.as_ref().map(Job::take) {
            self.search = None;
            self.found = r;
        }
        self.ask();
    }

    fn look_up(&mut self) {
        let words = self.words.trim().to_owned();
        if words.chars().count() < 2 {
            return;
        }
        let servers = self.servers.clone();
        self.found = None;
        self.search = Some(Job::start(move || net::search(&servers, &words)));
    }

    fn end_search(&mut self) {
        (self.searching, self.words, self.search, self.found) = (false, String::new(), None, None);
    }

    fn keep(&mut self, ui: &mut Ui, c: City) {
        self.end_search();
        if let Some(i) = self.kept.now.cities.iter().position(|k| k.is_at(&c)) {
            self.picked = i;
        } else if self.kept.now.cities.len() >= MOST_CITIES {
            ui.toast(tr("There is no room for more cities."));
        } else {
            let mut new = self.kept.now.clone();
            new.cities.push(c);
            self.picked = new.cities.len() - 1;
            log(&format!("{} cities kept", new.cities.len()));
            self.kept.change(new);
        }
        ui.ctx.request_repaint();
    }

    fn remove(&mut self, ui: &mut Ui, i: usize) {
        let mut new = self.kept.now.clone();
        if i < new.cities.len() {
            let c = new.cities.remove(i);
            _ = std::fs::remove_file(format!("{FOLDER}/{}", c.file()));
            log(&format!("{} cities kept", new.cities.len()));
            self.kept.change(new);
            self.picked = if i < self.picked { self.picked - 1 } else { self.picked }.min(self.kept.now.cities.len().saturating_sub(1));
            ui.toast(tr("Removed. Ctrl+Z brings it back."));
        }
    }

    fn keys(&mut self, ui: &mut Ui) {
        if !ui.ctx.has_keyboard() {
            return;
        }
        if ui.ctx.input.take_shortcut('f') {
            (self.searching, self.find_now) = (true, true);
        }
        if (self.searching || !self.words.is_empty() || self.found.is_some()) && ui.ctx.take_escape() {
            self.end_search();
        }
        if ui.ctx.input.take_shortcut('r') {
            self.refresh();
        }
        if self.typing || self.found.is_some() {
            return;
        }
        if ui.ctx.input.take_shortcut('z') && self.kept.undo() {
            self.picked = self.picked.min(self.kept.now.cities.len().saturating_sub(1));
        }
        for (key, by) in [(Key::Down, 1), (Key::Up, -1)] {
            if ui.ctx.input.take_key(key) {
                self.picked = self.picked.saturating_add_signed(by).min(self.kept.now.cities.len().saturating_sub(1));
            }
        }
        if ui.ctx.input.take_key(Key::Delete) {
            self.remove(ui, self.picked);
        }
    }

    fn search_field(&mut self, ui: &mut Ui, width: f32) {
        let r = ui.add(TextField::new(tr("Look up a city"), &mut self.words).search().width(width).max_length(80));
        if std::mem::take(&mut self.find_now) {
            ui.ctx.set_focus(Some(r.id));
        }
        self.typing |= r.focused;
        if r.changed {
            self.found = None;
        }
        if r.submitted(ui) {
            // Enter again takes the first one.
            let first = self.found.as_ref().and_then(|f| f.as_ref().ok()?.first().cloned());
            match first {
                Some(c) => self.keep(ui, c),
                None => self.look_up(),
            }
        }
    }

    fn cities(&mut self, ui: &mut Ui) {
        ui.spacing = 2.0;
        let (mut picked, mut removed) = (None, None);
        for (i, c) in self.kept.now.cities.iter().enumerate() {
            let f = self.last.get(&place(c));
            let end = f.map(|f| degrees_text(f.now.temp, self.kept.now.fahrenheit)).unwrap_or_default();
            let icon = f.map_or(icons::LOCATION, |f| icon_of(sky(f.now.code).0, f.now.day));
            let row = Row { icon: Some(icon), title: &c.name, detail: &c.region, end: &end, selected: i == self.picked, ..Row::default() };
            let r = row.show(ui, place(c));
            if r.clicked {
                picked = Some(i);
            }
            r.context_menu(ui, |ui| {
                if ui.add(MenuItem::new(tr("Remove")).icon(icons::TRASH).shortcut("Delete").destructive()).clicked {
                    removed = Some(i);
                }
            });
        }
        if let Some(i) = picked {
            self.picked = i;
            self.found = None;
            ui.ctx.request_repaint();
        }
        if let Some(i) = removed {
            self.remove(ui, i);
        }
    }

    fn results(&mut self, ui: &mut Ui) {
        if self.search.is_some() {
            waiting(ui, tr("Looking it up…"));
            return;
        }
        let mut chosen = None;
        match &self.found {
            Some(Ok(all)) if all.is_empty() => {
                kit::empty(ui, icons::SEARCH, tr("No such city"), tr("Look at the spelling, or try the name in English."), None);
            }
            Some(Ok(all)) => {
                Scroll::vertical().id("found").content_width(kit::PAGE).show(ui, |ui| {
                    ui.padded(20.0, |ui| {
                        ui.subheading(tr("Choose the right one"));
                        ui.spacing = 2.0;
                        for (i, c) in all.iter().enumerate() {
                            let row = Row { icon: Some(icons::LOCATION), title: &c.name, detail: &c.region, ..Row::default() };
                            if row.show(ui, i).clicked {
                                chosen = Some(c.clone());
                            }
                        }
                    });
                });
            }
            Some(Err(e)) if kit::empty(ui, icons::CLOUD_OFF, tr("That did not work"), e, Some(tr("Try again"))) => self.look_up(),
            _ => {}
        }
        if let Some(c) = chosen {
            self.keep(ui, c);
        }
    }

    fn page(&mut self, ui: &mut Ui) {
        let Some(c) = self.city().cloned() else {
            let text =
                tr("Look up a city to see its weather. The forecast comes from Open-Meteo, which gets the name that you look up and the place of the city.");
            if kit::empty(ui, icons::CLOUD_SUN, tr("No city yet"), text, Some(tr("Look up a city"))) {
                (self.searching, self.find_now) = (true, true);
            }
            return;
        };
        let wrong = self.wrong.get(&place(&c)).cloned();
        let Some(f) = self.last.get(&place(&c)) else {
            match wrong {
                Some(e) if !self.is_loading(&c) => {
                    if kit::empty(ui, icons::CLOUD_OFF, &c.name, &e, Some(tr("Try again"))) {
                        self.refresh();
                    }
                }
                _ => waiting(ui, tr("Asking for the weather…")),
            }
            return;
        };
        let (t, unit, narrow) = (now(), self.kept.now.fahrenheit, kit::is_narrow(ui));
        let mut again = false;
        Scroll::vertical().id(("city", place(&c))).content_width(720.0).show(ui, |ui| {
            ui.padded(if narrow { 14.0 } else { 24.0 }, |ui| {
                ui.spacing = 16.0;
                if let Some(e) = &wrong {
                    let text = format!("{e} {}", tr("This is the last forecast that came."));
                    again = Banner::warning(format!("{} {}", tr("Forecast from"), age(t.saturating_sub(f.at)))).text(text).action(tr("Try again")).show(ui);
                }
                head(ui, &c, f, unit, t);
                let hours = f.next_hours(t);
                if !hours.is_empty() {
                    ui.subheading(tr("Next hours"));
                    hour_strip(ui, hours, unit);
                }
                let days = f.next_days(t);
                if days.is_empty() {
                    ui.secondary(tr("The forecast is too old to say anything about today."));
                } else {
                    ui.subheading(tr("Next days"));
                    day_list(ui, f, days, unit, t);
                }
                ui.caption(format!(
                    "{} {}  ·  {}",
                    tr("Updated"),
                    age(t.saturating_sub(f.at)),
                    tr("Weather: Open-Meteo.com (CC BY 4.0). Names of places: GeoNames.")
                ));
            });
        });
        if again {
            self.refresh();
        }
    }
}

fn waiting(ui: &mut Ui, text: &str) {
    ui.space((0.4 * ui.available_height()).max(20.0));
    ui.row_centered(|ui| {
        ui.spinner();
        ui.secondary(text);
    });
}

/// How long ago something was.
fn age(seconds: u64) -> String {
    let count = |n: u64, one: &str, many: &str| format!("{n} {}", tr(if n == 1 { one } else { many }));
    match seconds {
        0..60 => tr("just now").into(),
        60..3600 => count(seconds / 60, "minute ago", "minutes ago"),
        3600..86400 => count(seconds / 3600, "hour ago", "hours ago"),
        _ => count(seconds / 86400, "day ago", "days ago"),
    }
}

fn icon_of(s: Sky, day: bool) -> Icon {
    match s {
        Sky::Clear if day => icons::SUN_SOLID,
        Sky::Clear => icons::MOON,
        Sky::Partly if day => icons::CLOUD_SUN_SOLID,
        Sky::Partly | Sky::Clouds => icons::CLOUD_SOLID,
        Sky::Fog => icons::CLOUD_FOG_SOLID,
        Sky::Drizzle | Sky::Rain => icons::CLOUD_RAIN_SOLID,
        Sky::Snow => icons::CLOUD_SNOW_SOLID,
        Sky::Storm => icons::CLOUD_LIGHTNING_SOLID,
        Sky::Unknown => icons::CLOUD_ALERT,
    }
}

fn ink_of(ui: &Ui, s: Sky, day: bool) -> Color {
    let (t, plain) = (&ui.ctx.theme, ui.surface.secondary());
    match s {
        Sky::Clear | Sky::Partly if day => t.warning,
        Sky::Drizzle | Sky::Rain | Sky::Snow => t.info,
        Sky::Storm => t.accent,
        _ => plain,
    }
}

/// The city and its weather at the moment.
fn head(ui: &mut Ui, c: &City, f: &Forecast, unit: bool, t: u64) {
    let (kind, name) = sky(f.now.code);
    let ink = ink_of(ui, kind, f.now.day);
    ui.spacing = 2.0;
    ui.heading(c.name.as_str());
    if !c.region.is_empty() {
        ui.secondary(c.region.as_str());
    }
    ui.space(8.0);
    let width = ui.available_width();
    let big = ui.layout_text(&degrees_text(f.now.temp, unit), &TextStyle::new(68.0).weight(Weight::Semibold), None);
    let r = ui.allocate(vec2(width, big.size.y.max(88.0)));
    let s = ui.surface;
    ui.painter().icon(vec2(r.min.x + 40.0, r.center().y), 80.0, icon_of(kind, f.now.day), ink);
    let x = r.min.x + 100.0;
    ui.painter().text(vec2(x, r.center().y - 0.5 * big.size.y), &big, s.text());
    let x = x + big.size.x + 20.0;
    let room = Some((r.max.x - x).max(60.0));
    let title = ui.layout_text(tr(name), &TextStyle::new(18.0).weight(Weight::Semibold).max_lines(2), room);
    let today = f.next_days(t).first().filter(|d| f.is_today(d.date, t));
    let range = today.map(|d| format!("{} {}  ·  {} {}", tr("High"), degrees_text(d.high, unit), tr("Low"), degrees_text(d.low, unit)));
    let range = range.map(|r| ui.layout_text(&r, &ui.ctx.theme.body().max_lines(1), room));
    let mut y = r.center().y - 0.5 * (title.size.y + range.as_ref().map_or(0.0, |r| r.size.y + 4.0));
    ui.painter().text(vec2(x, y), &title, s.text());
    y += title.size.y + 4.0;
    if let Some(l) = range {
        ui.painter().text(vec2(x, y), &l, s.secondary());
    }
    ui.space(12.0);
    let percent = |v: f32| format!("{} %", v.clamp(0.0, 100.0).round());
    let mut facts = Vec::new();
    facts.extend(f.now.feels.map(|v| (icons::THERMOMETER, "Feels like", degrees_text(v, unit))));
    facts.extend(f.now.humidity.map(|v| (icons::DROPS, "Humidity", percent(v))));
    facts.extend(f.now.wind.map(|v| (icons::WIND, "Wind", format!("{} {}", v.clamp(0.0, 999.0).round(), tr("km/h")))));
    if let Some(d) = today.filter(|d| !d.sunrise.is_empty() && !d.sunset.is_empty()) {
        facts.push((icons::SUNRISE, "Sunrise", clock_text(&d.sunrise)));
        facts.push((icons::SUNSET, "Sunset", clock_text(&d.sunset)));
    }
    let columns = if width < 480.0 { 2 } else { facts.len().max(1) };
    ui.grid(columns, 10.0, |ui, i| {
        if let Some((icon, name, value)) = facts.get(i) {
            fact(ui, *icon, tr(name), value);
        }
    });
    if columns < facts.len() {
        ui.space(10.0);
        ui.grid(columns, 10.0, |ui, i| {
            if let Some((icon, name, value)) = facts.get(i + columns) {
                fact(ui, *icon, tr(name), value);
            }
        });
    }
    ui.spacing = 16.0;
    ui.space(14.0);
}

/// `18:05` the way the user reads the clock.
fn clock_text(time: &str) -> String {
    let (h, m) = time.split_once(':').unwrap_or((time, "00"));
    h.parse().map_or_else(|_| time.to_owned(), |h: u8| if twelve() { format!("{}:{m} {}", (h + 11) % 12 + 1, half(h)) } else { time.to_owned() })
}

fn twelve() -> bool {
    rt::config_get(abi::config::CLOCK_12H) != 0
}

fn half(hour: u8) -> &'static str {
    if hour < 12 { "AM" } else { "PM" }
}

fn fact(ui: &mut Ui, icon: Icon, name: &str, value: &str) {
    let r = ui.allocate(vec2(ui.available_width(), 62.0));
    let s = ui.surface;
    let caption = ui.ctx.theme.caption().max_lines(1);
    let name = ui.layout_text(name, &caption, Some(r.width() - 34.0));
    let value = ui.layout_text(value, &ui.ctx.theme.body().weight(Weight::Semibold).max_lines(1), Some(r.width() - 20.0));
    let mut p = ui.painter();
    p.fill(r, Corners::Round(10.0), s.fill());
    p.icon(vec2(r.min.x + 17.0, r.min.y + 18.0), 15.0, icon, s.secondary());
    p.text(vec2(r.min.x + 29.0, r.min.y + 18.0 - 0.5 * name.size.y), &name, s.secondary());
    p.text(vec2(r.min.x + 10.0, r.min.y + 43.0 - 0.5 * value.size.y), &value, s.text());
}

fn hour_strip(ui: &mut Ui, hours: &[data::Hour], unit: bool) {
    const WIDTH: f32 = 58.0;
    const HEIGHT: f32 = 112.0;
    Scroll::horizontal().id("hours").height(HEIGHT + 12.0).show(ui, |ui| {
        let r = ui.allocate(vec2(WIDTH * hours.len() as f32, HEIGHT));
        let (s, caption, body) = (ui.surface, ui.ctx.theme.caption(), ui.ctx.theme.body().weight(Weight::Semibold));
        ui.painter().fill(r, Corners::Round(10.0), s.fill());
        for (i, h) in hours.iter().take(HOURS).enumerate() {
            let x = r.min.x + WIDTH * (i as f32 + 0.5);
            let (kind, _) = sky(h.code);
            let ink = ink_of(ui, kind, h.day);
            let time = match (i, twelve()) {
                (0, _) => tr("Now").to_owned(),
                (_, true) => format!("{} {}", (h.hour + 11) % 12 + 1, half(h.hour)),
                _ => format!("{:02}:00", h.hour),
            };
            let rain = h.rain.filter(|r| *r >= 5.0).map(|r| format!("{} %", r.min(100.0).round()));
            let texts = [
                (15.0, time, caption, s.secondary()),
                (73.0, degrees_text(h.temp, unit), body, s.text()),
                (96.0, rain.unwrap_or_default(), caption, s.secondary()),
            ];
            ui.painter().icon(vec2(x, r.min.y + 44.0), 24.0, icon_of(kind, h.day), ink);
            for (y, text, style, color) in texts {
                let l = ui.layout_text(&text, &style, None);
                ui.painter().text(vec2(x - 0.5 * l.size.x, r.min.y + y - 0.5 * l.size.y), &l, color);
            }
        }
    });
}

fn day_list(ui: &mut Ui, f: &Forecast, days: &[data::Day], unit: bool, t: u64) {
    const ROW: f32 = 40.0;
    let names = ui.ctx.theme.words.calendar;
    let (low, high) = days.iter().fold((f32::MAX, f32::MIN), |(l, h), d| (l.min(d.low), h.max(d.high)));
    let width = ui.available_width();
    let r = ui.allocate(vec2(width, ROW * days.len() as f32));
    let (s, accent) = (ui.surface, ui.ctx.theme.accent);
    let (body, caption) = (ui.ctx.theme.body().max_lines(1), ui.ctx.theme.caption().max_lines(1));
    ui.painter().fill(r, Corners::Round(10.0), s.fill());
    let name_width = if width < 480.0 { 92.0 } else { 150.0 };
    for (i, d) in days.iter().enumerate() {
        let y = r.min.y + ROW * (i as f32 + 0.5);
        let (kind, _) = sky(d.code);
        let ink = ink_of(ui, kind, true);
        let day = names.weekdays[usize::from(d.date.weekday())];
        let name = if f.is_today(d.date, t) { tr("Today").to_owned() } else { format!("{day} {}", d.date.day()) };
        let write = |ui: &mut Ui, x: f32, right: bool, text: &str, style: &TextStyle, room: f32, color: Color| {
            let l = ui.layout_text(text, style, Some(room));
            ui.painter().text(vec2(if right { x - l.size.x } else { x }, y - 0.5 * l.size.y), &l, color);
        };
        let x = r.min.x + 14.0;
        write(ui, x, false, &name, &body, name_width - 8.0, s.text());
        let x = x + name_width;
        ui.painter().icon(vec2(x + 10.0, y), 22.0, icon_of(kind, true), ink);
        if let Some(rain) = d.rain.filter(|r| *r >= 5.0) {
            write(ui, x + 28.0, false, &format!("{} %", rain.min(100.0).round()), &caption, 44.0, s.secondary());
        }
        let x = x + 74.0;
        write(ui, x + 38.0, true, &degrees_text(d.low, unit), &body, 60.0, s.secondary());
        write(ui, r.max.x - 14.0, true, &degrees_text(d.high, unit), &body.weight(Weight::Semibold), 60.0, s.text());
        let track = rect(x + 48.0, y - 3.0, (r.max.x - 60.0 - x - 48.0).max(10.0), 6.0);
        let at = |v: f32| track.min.x + track.width() * ((v - low) / (high - low).max(0.1)).clamp(0.0, 1.0);
        let part = rect(at(d.low), track.min.y, (at(d.high) - at(d.low)).max(6.0), 6.0);
        ui.painter().fill(track, Corners::Capsule, s.strong_fill());
        ui.painter().fill(part, Corners::Capsule, accent);
    }
}

impl Program for Weather {
    fn setup(&mut self, _: &mut Context) {
        rt::win::timer_set(TICK, 60_000);
    }

    fn system_event(&mut self, ctx: &mut Context, e: &abi::Event) -> bool {
        // The age of the forecast changes, and it may be time for a new one.
        let mine = e.kind == abi::ev::TIMER && e.code == TICK;
        if mine {
            ctx.request_repaint();
        }
        mine
    }

    fn header(&mut self, ui: &mut Ui) {
        if self.kept.is_broken() {
            return;
        }
        self.keys(ui);
        self.typing = false;
        let narrow = kit::is_narrow(ui);
        if narrow && let Some(c) = self.city() {
            let name = c.name.clone();
            MenuButton::new(name).icon(icons::LOCATION).chevron().show(ui, |ui| {
                for (i, c) in self.kept.now.cities.iter().enumerate() {
                    if ui.add(MenuItem::new(c.name.as_str()).checked(i == self.picked)).clicked {
                        self.picked = i;
                    }
                }
            });
        }
        ui.row_right(|ui| {
            let any = !self.kept.now.cities.is_empty();
            let mut unit = self.kept.now.fahrenheit;
            let (mut again, mut gone) = (false, false);
            more(ui, tr("More"), 210.0, |ui| {
                ui.enabled(any, |ui| {
                    again = ui.add(MenuItem::new(tr("Refresh")).icon(icons::REFRESH).shortcut("Ctrl+R")).clicked;
                });
                for (name, f) in [("Celsius (°C)", false), ("Fahrenheit (°F)", true)] {
                    if ui.add(MenuItem::new(tr(name)).checked(unit == f)).clicked {
                        unit = f;
                    }
                }
                ui.enabled(any, |ui| {
                    gone = ui.add(MenuItem::new(tr("Remove this city")).icon(icons::TRASH).destructive()).clicked;
                });
            });
            if unit != self.kept.now.fahrenheit {
                let new = data::Kept { fahrenheit: unit, ..self.kept.now.clone() };
                self.kept.change(new);
            }
            if again {
                self.refresh();
            }
            if gone {
                self.remove(ui, self.picked);
            }
            if narrow {
                if tool(ui, icons::SEARCH, tr("Look up a city")) {
                    if self.searching {
                        self.end_search();
                    } else {
                        (self.searching, self.find_now) = (true, true);
                    }
                }
            } else {
                self.search_field(ui, 220.0);
            }
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        if self.kept.show_broken(ui) {
            return;
        }
        self.news();
        let mut all = ui.available();
        if self.kept.trouble().is_some() {
            let head = ui.at(ui.id().with("trouble"), all.shrink(12.0), |ui| self.kept.show_trouble(ui));
            all.min.y = head.rect.max.y;
        }
        let narrow = kit::is_narrow(ui);
        if narrow && self.searching {
            let r = rect(all.min.x + 12.0, all.min.y + 8.0, all.width() - 24.0, ui.ctx.theme.control_height);
            ui.at(ui.id().with("search"), r, |ui| self.search_field(ui, r.width()));
            all.min.y = r.max.y + 4.0;
        }
        let id = ui.id();
        let side = if narrow || self.kept.now.cities.is_empty() { 0.0 } else { kit::SIDE + 20.0 };
        if side > 0.0 {
            ui.at(id.with("side"), rect(all.min.x, all.min.y, side, all.height()), |ui| {
                Scroll::vertical().id("side").show(ui, |ui| ui.padded(10.0, |ui| self.cities(ui)));
            });
        }
        let rest = rect(all.min.x + side, all.min.y, all.width() - side, all.height());
        ui.at(id.with("page"), rest, |ui| {
            if self.search.is_some() || self.found.is_some() {
                self.results(ui);
            } else {
                self.page(ui);
            }
        });
    }

    fn close_requested(&mut self, _: &mut Context) -> bool {
        self.kept.may_close()
    }
}

/// Answers a command in the terminal, and writes the same to the log.
fn tell(s: &str) {
    println!("weather: {s}");
    log(s);
}

fn command(servers: &Servers, args: &[String]) -> i32 {
    let [what, words @ ..] = args else { return usage() };
    let words = words.join(" ");
    if !matches!(what.as_str(), "--search" | "--now") || words.trim().is_empty() {
        return usage();
    }
    let found = match net::search(servers, &words) {
        Ok(f) => f,
        Err(e) => {
            tell(&format!("cannot look it up: {e}"));
            return 1;
        }
    };
    if what == "--search" {
        for c in &found {
            println!("{}\t{}", c.name, c.region);
        }
        tell(&format!("{} cities found", found.len()));
        return 0;
    }
    let Some(c) = found.first() else {
        tell("no such city");
        return 1;
    };
    match net::forecast(servers, c) {
        Ok((f, _)) => {
            let t = now();
            tell(&format!("{}: {}C, {}", c.name, degrees_text(f.now.temp, false), sky(f.now.code).1));
            for d in f.next_days(t) {
                println!(
                    "{}-{:02}-{:02}\t{}\t{}\t{}",
                    d.date.year(),
                    d.date.month(),
                    d.date.day(),
                    degrees_text(d.low, false),
                    degrees_text(d.high, false),
                    sky(d.code).1
                );
            }
            0
        }
        Err(e) => {
            tell(&format!("no forecast: {e}"));
            1
        }
    }
}

fn usage() -> i32 {
    println!("usage: weather [--from ADDRESS] [--search WORDS | --now WORDS]");
    2
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let mut args = rt::args();
    let mut servers = Servers::default();
    if args.first().is_some_and(|a| a == "--from") && args.len() > 1 {
        let address = args[1].trim_end_matches('/').to_owned();
        servers = Servers { forecast: address.clone(), places: address };
        args.drain(..2);
    }
    if !args.is_empty() {
        std::process::exit(command(&servers, &args));
    }
    App::new("Weather").size(860.0, 640.0).run_program(Weather::new(servers));
}
