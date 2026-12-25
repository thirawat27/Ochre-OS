//! Clock: the time, cities of the world, alarms, a stopwatch and a timer. Alarms and timers ring
//! while the program is open, also when it is minimized. The cities have their standard time,
//! without rules for summer time.
//!
//! `clock --check HH:MM` tells whether a time is valid; `clock --timer SECONDS` starts a timer.

mod times;

use std::time::Duration;

use abi::ev;
use alovira::prelude::*;
use alovira::{Date, Key, Ringing, icons, is_thai, kit};
use notepad::parts::tool;

use times::{Alarm, DAY, LONGEST, add_alarm, due, fine, hms, next, parse_duration, parse_hm, read_alarms, write_alarms};

const TIMER_SECTION: usize = 4;
/// The timer of the system that wakes the program for what is due.
const WAKE: u32 = 7;
const ALARMS: &str = "/home/.alarms";

/// Names, and minutes from the world time.
const CITIES: [(&str, &str, i32); 14] = [
    ("Bangkok", "กรุงเทพฯ", 7 * 60),
    ("Tokyo", "โตเกียว", 9 * 60),
    ("Seoul", "โซล", 9 * 60),
    ("Beijing", "ปักกิ่ง", 8 * 60),
    ("Singapore", "สิงคโปร์", 8 * 60),
    ("New Delhi", "นิวเดลี", 5 * 60 + 30),
    ("Dubai", "ดูไบ", 4 * 60),
    ("Moscow", "มอสโก", 3 * 60),
    ("Paris", "ปารีส", 60),
    ("London", "ลอนดอน", 0),
    ("New York", "นิวยอร์ก", -5 * 60),
    ("Los Angeles", "ลอสแอนเจลิส", -8 * 60),
    ("Sydney", "ซิดนีย์", 10 * 60),
    ("Auckland", "โอ๊คแลนด์", 12 * 60),
];

fn log(s: &str) {
    rt::log(&format!("clock: {s}"));
}

fn uptime() -> u64 {
    rt::time::uptime_ms()
}

fn date_text(ui: &Ui, secs: u64) -> String {
    let names = ui.ctx.theme.words.calendar;
    let d = Date::from_days((secs / DAY) as i64);
    let month = names.months[usize::from(d.month()) - 1];
    let year = d.year() + names.year_offset;
    let day = usize::from(d.weekday());
    if is_thai() {
        let days = ["จันทร์", "อังคาร", "พุธ", "พฤหัสบดี", "ศุกร์", "เสาร์", "อาทิตย์"];
        let era = if names.year_offset == 0 { "ค.ศ." } else { "พ.ศ." };
        format!("วัน{}ที่ {} {month} {era} {year}", days[day], d.day())
    } else {
        let days = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
        format!("{} {} {month} {year}", days[day], d.day())
    }
}

/// Something that adds up time while it runs.
#[derive(Default)]
struct Stopwatch {
    since: Option<u64>,
    before: u64,
    /// The time at each lap, the last one first.
    laps: Vec<u64>,
}

impl Stopwatch {
    fn now(&self) -> u64 {
        self.before + self.since.map_or(0, |s| uptime() - s)
    }

    fn turn(&mut self) {
        self.before = self.now();
        self.since = if self.since.is_none() { Some(uptime()) } else { None };
    }
}

struct Timer {
    text: String,
    error: String,
    total: u64,
    left: u64,
    /// When it is over, while it runs.
    end: Option<u64>,
}

impl Timer {
    fn left(&self) -> u64 {
        self.end.map_or(self.left, |e| e.saturating_sub(uptime()))
    }
}

struct Clock {
    section: usize,
    alarms: Vec<Alarm>,
    new: String,
    error: String,
    /// Up to when the alarms have been looked at.
    seen: u64,
    watch: Stopwatch,
    timer: Timer,
    /// What rings, until the user stops it.
    rings: Option<(String, Ringing)>,
}

impl Clock {
    fn new() -> Self {
        let alarms = read_alarms(&std::fs::read_to_string(ALARMS).unwrap_or_default());
        let timer = Timer { text: "05:00".into(), error: String::new(), total: 0, left: 0, end: None };
        let watch = Stopwatch::default();
        let c = Self { section: 0, alarms, new: "07:00".into(), error: String::new(), seen: rt::time::local_secs(), watch, timer, rings: None };
        c.wake_up();
        c
    }

    fn sections() -> [(Icon, &'static str); 5] {
        [(icons::CLOCK, tr("Clock")), (icons::GLOBE, tr("World")), (icons::ALARM, tr("Alarm")), (icons::WATCH, tr("Stopwatch")), (icons::TIMER, tr("Timer"))]
    }

    /// Asks the system for an event when the next thing is due.
    fn wake_up(&self) {
        let now = rt::time::local_secs();
        let alarm = self.alarms.iter().filter(|a| a.on).map(|a| (next(*a, now) - now) * 1000 + 50);
        let timer = self.timer.end.map(|e| e.saturating_sub(uptime()) + 5);
        // Not later than in a minute, because the user may set the clock.
        rt::win::timer_set(WAKE, alarm.chain(timer).min().map_or(0, |ms| ms.clamp(1, 60_000)));
    }

    /// Rings for what is due.
    fn tick(&mut self) {
        let now = rt::time::local_secs();
        if let Some(a) = due(&self.alarms, self.seen, now) {
            let text = a.text();
            log(&format!("alarm {text} rang"));
            _ = rt::win::notify(tr("Alarm"), &text, "clock");
            self.rings = Some((format!("{} {text}", tr("Alarm")), Ringing::start("alarm")));
        }
        self.seen = now;
        if self.timer.end.is_some_and(|e| uptime() >= e) {
            (self.timer.end, self.timer.left) = (None, 0);
            log("timer finished");
            _ = rt::win::notify(tr("Timer finished"), tr("Time is up."), "clock");
            self.rings = Some((tr("Time is up.").into(), Ringing::start("alarm")));
        }
        self.wake_up();
    }

    fn keep_alarms(&mut self) {
        if std::fs::write(ALARMS, write_alarms(&self.alarms)).is_err() {
            self.error = tr("The alarms could not be saved.").into();
        }
        self.wake_up();
    }

    fn start_timer(&mut self, secs: u64) {
        let ms = secs * 1000;
        self.timer = Timer { text: std::mem::take(&mut self.timer.text), error: String::new(), total: ms, left: ms, end: Some(uptime() + ms) };
        log(&format!("timer started for {secs} s"));
        self.wake_up();
    }

    /// Starts the timer, pauses it, or lets it go on.
    fn turn_timer(&mut self) {
        if self.timer.end.is_some() {
            (self.timer.left, self.timer.end) = (self.timer.left(), None);
            self.wake_up();
        } else if self.timer.left > 0 {
            self.timer.end = Some(uptime() + self.timer.left);
            self.wake_up();
        } else if let Some(secs) = parse_duration(&self.timer.text) {
            self.start_timer(secs);
        } else {
            self.timer.error = tr("Not a duration (use MM:SS or HH:MM:SS)").into();
            log(&format!("refused timer {:?}", self.timer.text));
        }
    }

    fn time(&self, ui: &mut Ui) {
        let now = rt::time::local_secs();
        let area = ui.available().shrink(16.0);
        let side = (area.height() - 130.0).min(area.width()).clamp(80.0, 340.0);
        let top = area.min.y + 0.5 * (area.height() - side - 120.0).max(0.0);
        let face = Rect::from_center_size(vec2(area.center().x, top + 0.5 * side), vec2(side, side));
        let (s, accent) = (ui.surface, ui.ctx.theme.accent);
        let (c, r) = (face.center(), 0.5 * side);
        let at = |part: f64, far: f32| {
            let a = part as f32 * std::f32::consts::TAU;
            c + vec2(a.sin(), -a.cos()) * (far * r)
        };
        let paper = if ui.ctx.theme.dark { Color::WHITE.alpha(0.06) } else { Color::WHITE };
        let mut p = ui.painter();
        p.fill(face, Corners::Capsule, paper);
        for i in 0..60 {
            let hour = i % 5 == 0;
            let t = f64::from(i) / 60.0;
            p.line(at(t, if hour { 0.86 } else { 0.92 }), at(t, 0.96), if hour { 2.5 } else { 1.0 }, if hour { s.secondary() } else { s.tertiary() });
        }
        let part = |of: u64| (now % of) as f64 / of as f64;
        p.line(c, at(part(43200), 0.52), 0.05 * r, s.text());
        p.line(c, at(part(3600), 0.78), 0.032 * r, s.text());
        p.line(at(part(60) + 0.5, 0.14), at(part(60), 0.86), 2.0, accent);
        p.fill(Rect::from_center_size(c, vec2(0.1 * r, 0.1 * r)), Corners::Capsule, accent);
        let (_, _, _, h, m, sec) = rt::time::civil(now);
        let big = TextStyle::new(if area.width() < 360.0 { 40.0 } else { 52.0 }).weight(Weight::Bold);
        let digits = ui.layout_text(&format!("{h:02}:{m:02}:{sec:02}"), &big, None);
        ui.painter().text(vec2(c.x - 0.5 * digits.size.x, face.max.y + 14.0), &digits, s.text());
        let body = ui.ctx.theme.body();
        let date = date_text(ui, now);
        let date = ui.layout_text(&date, &body, None);
        ui.painter().text(vec2(c.x - 0.5 * date.size.x, face.max.y + 20.0 + digits.size.y), &date, s.secondary());
        ui.ctx.request_repaint_after(Duration::from_millis(1000 - rt::time::now_ms() % 1000));
    }

    fn world(&self, ui: &mut Ui) {
        let utc = (rt::time::now_ms() / 1000) as i64;
        let own = rt::config_get(abi::config::TZ_OFFSET) as i32;
        let columns = if ui.available_width() > 480.0 { 2 } else { 1 };
        for row in CITIES.chunks(columns) {
            ui.grid(columns, 10.0, |ui, i| {
                let Some((en, th, off)) = row.get(i) else { return };
                let local = (utc + i64::from(*off) * 60).max(0) as u64;
                let (_, _, _, h, m, _) = rt::time::civil(local);
                let diff = off - own;
                let sign = if diff > 0 { "+" } else { "−" };
                let rel = if diff == 0 { tr("same time").to_owned() } else { format!("{sign}{}:{:02}", diff.abs() / 60, diff.abs() % 60) };
                ui.card(|ui| {
                    ui.row(|ui| {
                        let w = ui.available_width();
                        ui.column(w - 96.0, |ui| {
                            ui.spacing = 2.0;
                            ui.strong(if is_thai() { *th } else { *en });
                            ui.caption(rel);
                        });
                        let ink = ui.surface.text();
                        ui.text(&format!("{h:02}:{m:02}"), &TextStyle::new(26.0).weight(Weight::Semibold), ink);
                    });
                });
            });
        }
        ui.caption(tr("Without summer time."));
        ui.ctx.request_repaint_after(Duration::from_millis(60_000 - rt::time::now_ms() % 60_000));
    }

    fn alarm(&mut self, ui: &mut Ui) {
        ui.row(|ui| {
            let r = ui.add(TextField::new("HH:MM", &mut self.new).name("alarm").icon(icons::ALARM).width(150.0).max_length(5));
            if r.submitted(ui) | ui.prominent_button(tr("Set alarm")).clicked {
                match parse_hm(&self.new) {
                    Some(at) if add_alarm(&mut self.alarms, at) => {
                        self.error.clear();
                        self.keep_alarms();
                        log(&format!("alarm set for {}", Alarm { at, on: true }.text()));
                    }
                    Some(_) => self.error = tr("There are too many alarms.").into(),
                    None => {
                        self.error = tr("Not a time (use HH:MM, 00:00 to 23:59)").into();
                        log(&format!("refused alarm time {:?}", self.new));
                    }
                }
            }
        });
        if !self.error.is_empty() {
            Banner::error(self.error.as_str()).show(ui);
        }
        if self.alarms.is_empty() {
            ui.secondary(tr("No alarm set."));
            return;
        }
        let (mut gone, mut changed) = (None, false);
        let now = rt::time::local_secs();
        ui.card(|ui| {
            for (i, a) in self.alarms.iter_mut().enumerate() {
                let left = (next(*a, now) - now).div_ceil(60);
                let rest = if a.on { format!("{} {}:{:02}", tr("rings in"), left / 60, left % 60) } else { String::new() };
                ui.keyed(a.at, |ui| {
                    ui.setting(a.text(), |ui| {
                        ui.caption(rest);
                        changed |= ui.add(Toggle::new(a.text(), &mut a.on).hide_label()).changed;
                        if ui.add(Button::icon_only(icons::TRASH).plain().small()).tooltip(ui, tr("Remove")).clicked {
                            gone = Some(i);
                        }
                    });
                });
            }
        });
        if let Some(i) = gone {
            self.alarms.remove(i);
        }
        if changed || gone.is_some() {
            self.keep_alarms();
        }
        ui.caption(tr("Alarms ring every day while Clock is open, also when it is minimized."));
        ui.ctx.request_repaint_after(Duration::from_secs(60 - now % 60));
    }

    fn stopwatch(&mut self, ui: &mut Ui) {
        let running = self.watch.since.is_some();
        let free = !ui.ctx.wants_keyboard() && ui.ctx.has_keyboard();
        big(ui, &fine(self.watch.now()));
        ui.row_centered(|ui| {
            let go = Button::new(tr(if running { "Stop" } else { "Start" })).icon(if running { icons::PAUSE } else { icons::PLAY });
            if ui.add(go.prominent().id("go").min_width(110.0)).clicked || free && ui.ctx.input.take_key(Key::Space) {
                self.watch.turn();
            }
            if ui.enabled(running, |ui| ui.button(tr("Lap")).clicked) || running && free && ui.ctx.input.take_key(Key::Enter) {
                let now = self.watch.now();
                self.watch.laps.insert(0, now);
                self.watch.laps.truncate(50);
            }
            if ui.enabled(self.watch.now() > 0, |ui| ui.button(tr("Reset")).clicked) {
                self.watch = Stopwatch::default();
            }
        });
        let laps = &self.watch.laps;
        if !laps.is_empty() {
            ui.card(|ui| {
                for (i, t) in laps.iter().enumerate() {
                    let own = t - laps.get(i + 1).unwrap_or(&0);
                    ui.setting(format!("{} {}", tr("Lap"), laps.len() - i), |ui| {
                        ui.label(fine(*t));
                        ui.secondary(format!("+{}", fine(own)));
                    });
                }
            });
        }
        if running {
            ui.ctx.request_repaint_after(Duration::from_millis(33));
        }
    }

    fn timer(&mut self, ui: &mut Ui) {
        let left = self.timer.left();
        let active = left > 0;
        if active {
            let part = left as f32 / self.timer.total.max(1) as f32;
            let accent = ui.ctx.theme.accent;
            // Rounded up, so that it ends when it shows nothing any more.
            ui.row_centered(|ui| ui.add(Gauge::new(hms(left.div_ceil(1000) * 1000), part).diameter(210.0).thickness(12.0).font_size(40.0).tint(accent)));
        } else {
            big(ui, &parse_duration(&self.timer.text).map_or("--:--".into(), |s| hms(s * 1000)));
            // In the middle, as all else on this page.
            for row in [1, 3, 5, 10, 25, 60].chunks(if ui.available_width() < 520.0 { 3 } else { 6 }) {
                ui.row_centered(|ui| {
                    for minutes in row {
                        if ui.add(Chip::new(format!("{minutes} {}", tr("min")))).clicked {
                            self.start_timer(minutes * 60);
                        }
                    }
                });
            }
        }
        let mut turn = false;
        ui.row_centered(|ui| {
            if !active {
                let r = ui.add(TextField::new("MM:SS", &mut self.timer.text).name("timer").width(120.0).max_length(8));
                turn |= r.submitted(ui);
            }
            let (name, icon) = if self.timer.end.is_some() { ("Pause", icons::PAUSE) } else { ("Start", icons::PLAY) };
            turn |= ui.add(Button::new(tr(name)).icon(icon).prominent().id("go").min_width(110.0)).clicked;
            if active && ui.button(tr("Reset")).clicked {
                (self.timer.end, self.timer.left) = (None, 0);
                self.wake_up();
            }
        });
        if !ui.ctx.wants_keyboard() && ui.ctx.has_keyboard() {
            turn |= ui.ctx.input.take_key(Key::Space);
        }
        if turn {
            self.turn_timer();
        }
        if !self.timer.error.is_empty() {
            Banner::error(self.timer.error.as_str()).show(ui);
        }
        if self.timer.end.is_some() {
            ui.ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn ringing(&mut self, ui: &mut Ui) {
        let Some((what, _)) = &self.rings else { return };
        let mut open = true;
        let title = what.clone();
        if ui.alert(&mut open, &title, "", &[tr("Dismiss")]).is_some() || !open {
            self.rings = None;
            // The header was drawn before.
            ui.ctx.request_repaint();
        }
    }
}

/// Digits that one can read from far away.
fn big(ui: &mut Ui, text: &str) {
    let size = (0.17 * ui.available_width()).clamp(34.0, 72.0);
    let ink = ui.surface.text();
    let l = ui.layout_text(text, &TextStyle::new(size).weight(Weight::Bold), None);
    let place = ui.allocate(vec2(ui.available_width(), l.size.y + 16.0));
    // Digits differ in width, and must not make the text jump.
    let x = place.center().x - 0.5 * (l.size.x / 8.0).round() * 8.0;
    ui.painter().text(vec2(x, place.min.y + 8.0), &l, ink);
}

impl Program for Clock {
    fn header(&mut self, ui: &mut Ui) {
        // Any of the big keys makes it quiet.
        if self.rings.is_some() && [Key::Enter, Key::Escape, Key::Space].into_iter().any(|k| ui.ctx.input.take_key(k)) {
            self.rings = None;
        }
        kit::sections_menu(ui, &mut self.section, &Self::sections());
        // What runs shows on the other pages too.
        ui.row_right(|ui| {
            if self.timer.end.is_some() && self.section != TIMER_SECTION {
                let label = hms(self.timer.left().div_ceil(1000) * 1000);
                if ui.add(Button::new(label).icon(icons::TIMER).id("timer")).clicked {
                    self.section = TIMER_SECTION;
                }
                ui.ctx.request_repaint_after(Duration::from_millis(500));
            }
            if self.rings.is_some() && tool(ui, icons::BELL_OFF, tr("Dismiss")) {
                self.rings = None;
            }
        });
    }

    fn system_event(&mut self, _ctx: &mut Context, e: &abi::Event) -> bool {
        if e.kind == ev::TIMER && e.code == WAKE {
            self.tick();
            return true;
        }
        false
    }

    fn ui(&mut self, ui: &mut Ui) {
        for (i, digit) in ['1', '2', '3', '4', '5'].into_iter().enumerate() {
            if ui.ctx.has_keyboard() && ui.ctx.input.take_shortcut(digit) {
                self.section = i;
            }
        }
        let rows = Self::sections();
        let mut section = self.section;
        kit::sections(ui, &mut section, &rows, |ui, i| match i {
            0 => self.time(ui),
            1 => kit::page(ui, "world", rows[1].1, |ui| self.world(ui)),
            2 => kit::page(ui, "alarm", rows[2].1, |ui| self.alarm(ui)),
            3 => kit::page(ui, "stopwatch", rows[3].1, |ui| self.stopwatch(ui)),
            _ => kit::page(ui, "timer", rows[4].1, |ui| self.timer(ui)),
        });
        self.section = section;
        self.ringing(ui);
    }
}

fn check(t: &str) -> i32 {
    match parse_hm(t) {
        Some(m) => {
            println!("clock: {t} is {:02}:{:02}", m / 60, m % 60);
            log(&format!("valid time {t:?}"));
            0
        }
        None => {
            println!("clock: {t:?} is not a time (HH:MM, 00:00 to 23:59)");
            log(&format!("refused time {t:?}"));
            1
        }
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let args = rt::args();
    if args.first().is_some_and(|a| a == "--check") {
        std::process::exit(check(args.get(1).map_or("", String::as_str)));
    }
    let mut clock = Clock::new();
    if let Some(i) = args.iter().position(|a| a == "--timer") {
        // Plain seconds may have more than two digits.
        let seconds = |s: &String| parse_duration(s).or_else(|| s.parse().ok().filter(|n| (1..=LONGEST).contains(n)));
        match args.get(i + 1).and_then(seconds) {
            Some(s) => {
                clock.section = TIMER_SECTION;
                clock.start_timer(s);
            }
            None => log("refused --timer"),
        }
    }
    log("ready");
    App::new("Clock").size(780.0, 560.0).run_program(clock);
}
