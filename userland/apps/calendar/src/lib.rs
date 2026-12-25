//! Calendar: a month or a week, and the events of the chosen day, kept in `/home/.calendar`.
//!
//! From a terminal: `calendar --add YYYY-MM-DD [HH:MM] TEXT`, `calendar --list YYYY-MM-DD`,
//! `calendar --remove YYYY-MM-DD N`.

mod model;

use alovira::access::{AccessNode, Role};
use alovira::context::Command;
use alovira::prelude::*;
use alovira::{Date, DatePicker, Key, icons, kit};
use notepad::parts::{Row, tool};

use model::{Events, Item, MAX_TEXT, date_text, monday, parse_date, parse_time, weeks};

fn log(s: &str) {
    rt::log(&format!("calendar: {s}"));
}

fn today() -> Date {
    Date::from_days((rt::time::local_secs() / 86400) as i64)
}

/// The event that is being written.
struct Form {
    /// The one it takes the place of.
    old: Option<usize>,
    date: Date,
    time: String,
    text: String,
    error: String,
    focus: bool,
}

struct Calendar {
    day: Date,
    week: bool,
    events: Events,
    /// The events before each change.
    undo: Vec<Events>,
    picked: Option<usize>,
    form: Option<Form>,
    search: String,
    trouble: Option<String>,
}

impl Calendar {
    fn go(&mut self, day: Date) {
        if (1900..=2200).contains(&day.year()) {
            (self.day, self.picked) = (day, None);
        }
    }

    fn turn(&mut self, by: i32) {
        self.go(if self.week { self.day.add_days(i64::from(7 * by)) } else { self.day.add_months(by) });
    }

    fn change(&mut self, new: Events) {
        let old = std::mem::replace(&mut self.events, new);
        self.undo.push(old);
        self.keep();
    }

    fn keep(&mut self) {
        self.picked = None;
        self.trouble = self.events.save().err();
    }

    fn write(&mut self, old: Option<usize>) {
        let item = old.and_then(|i| self.events.0.get(i));
        self.form = Some(Form {
            old,
            date: item.map_or(self.day, |i| i.date),
            time: item.map_or(String::new(), |i| i.time.clone()),
            text: item.map_or(String::new(), |i| i.text.clone()),
            error: String::new(),
            focus: true,
        });
    }

    fn remove(&mut self, ui: &mut Ui, i: usize) {
        let mut new = self.events.clone();
        new.0.remove(i);
        self.change(new);
        ui.toast(tr("Removed. Ctrl+Z brings it back."));
    }

    fn keys(&mut self, ui: &mut Ui) {
        if !ui.ctx.has_keyboard() || ui.ctx.wants_keyboard() || self.form.is_some() {
            return;
        }
        if ui.ctx.input.take_shortcut('z')
            && let Some(old) = self.undo.pop()
        {
            self.events = old;
            self.keep();
        }
        if ui.ctx.input.take_shortcut('n') {
            self.write(None);
        }
        for (key, by) in [(Key::Left, -1), (Key::Right, 1), (Key::Up, -7), (Key::Down, 7)] {
            if ui.ctx.input.take_key(key) {
                self.go(self.day.add_days(by));
            }
        }
        for (key, by) in [(Key::PageUp, -1), (Key::PageDown, 1)] {
            if ui.ctx.input.take_key(key) {
                self.turn(by);
            }
        }
        if ui.ctx.input.take_key(Key::Home) {
            self.go(today());
        }
        if let Some(i) = self.picked
            && ui.ctx.input.take_key(Key::Delete)
        {
            self.remove(ui, i);
        }
    }

    /// The days of a month or a week, with what fits of their events.
    fn days(&mut self, ui: &mut Ui, area: Rect) {
        const HEAD: f32 = 24.0;
        let narrow = area.width() < 520.0;
        let names = ui.ctx.theme.words.calendar;
        let now = today();
        // A narrow week has its days below each other.
        let listed = self.week && narrow;
        let (start, columns, rows) = if self.week {
            (monday(self.day), if listed { 1 } else { 7 }, if listed { 7 } else { 1 })
        } else {
            let (s, w) = weeks(self.day);
            (s, 7, w)
        };
        let head = if listed { 0.0 } else { HEAD };
        let (w, h) = (area.width() / columns as f32, (area.height() - head) / rows as f32);
        let (s, accent, danger) = (ui.surface, ui.ctx.theme.accent, ui.ctx.theme.danger);
        let small = ui.ctx.theme.caption().max_lines(1);
        let body = ui.ctx.theme.body();
        if !listed {
            for i in 0..7 {
                let l = ui.layout_text(names.weekdays[i], &small, None);
                let at = vec2(area.min.x + w * (i as f32 + 0.5) - 0.5 * l.size.x, area.min.y + 2.0);
                ui.painter().text(at, &l, if i == 6 { danger } else { s.secondary() });
            }
        }
        let mut chosen = None;
        for i in 0..columns * rows {
            let day = start.add_days(i as i64);
            let cell = rect(area.min.x + w * (i % columns) as f32, area.min.y + head + h * (i / columns) as f32, w, h).shrink(2.0);
            let id = ui.id().with(("day", day.days()));
            let r = ui.interact(id, cell, Sense::Press);
            if r.clicked || r.double_clicked {
                chosen = Some((day, r.double_clicked));
            }
            let (is_now, on, inside) = (day == now, day == self.day, self.week || day.month() == self.day.month());
            // Days are sheets of paper, and what is not of this month lies further back.
            let paper = if ui.ctx.theme.dark { Color::WHITE.alpha(0.06) } else { Color::WHITE };
            let fill = if on {
                accent.alpha(0.14)
            } else if r.hovered {
                s.fill()
            } else {
                paper
            };
            ui.painter().fill(cell, Corners::Round(8.0), if inside || on { fill } else { fill.fade(0.3) });
            if on {
                ui.painter().stroke(cell, Corners::Round(8.0), 1.5, accent);
            }
            let mut number = day.day().to_string();
            if listed {
                number = format!("{} {number}", names.weekdays[i]);
            }
            let l = ui.layout_text(&number, &if is_now { body.weight(Weight::Bold) } else { body }, None);
            let at = cell.min + vec2(9.0, 5.0);
            if is_now {
                let plate = rect(at.x - 6.0, at.y - 2.0, l.size.x + 12.0, l.size.y + 4.0);
                ui.painter().fill(plate, Corners::Capsule, accent);
            }
            let sunday = day.weekday() == 6;
            let ink = if is_now {
                accent.contrasting()
            } else if sunday {
                danger
            } else {
                s.text()
            };
            ui.painter().text(at, &l, if inside { ink } else { ink.fade(0.4) });

            let range = self.events.of(day);
            let count = range.len();
            ui.describe(|| AccessNode::new(id, Role::Button, cell, format!("{} {count}", date_text(day))).selected(on));
            if count == 0 {
                continue;
            }
            // Titles where they can be read, else dots.
            let (left, mut y) = if listed { (cell.min.x + 74.0, cell.min.y + 5.0) } else { (cell.min.x + 5.0, at.y + l.size.y + 5.0) };
            let line = 18.0;
            let fits = ((cell.max.y - 3.0 - y) / line).floor().max(0.0) as usize;
            if fits == 0 || cell.max.x - left < 44.0 {
                for k in 0..count.min(3) {
                    let dot =
                        Rect::from_center_size(vec2(cell.center().x + 8.0 * (k as f32 - 0.5 * (count.min(3) - 1) as f32), cell.max.y - 7.0), vec2(5.0, 5.0));
                    ui.painter().fill(dot, Corners::Capsule, accent);
                }
                continue;
            }
            let shown = if count > fits { fits - 1 } else { count };
            let width = cell.max.x - 5.0 - left;
            for item in &self.events.0[range.start..range.start + shown] {
                let text = if item.time.is_empty() { item.text.clone() } else { format!("{} {}", item.time, item.text) };
                let l = ui.layout_text(&text, &small, Some(width - 9.0));
                ui.painter().fill(rect(left, y + 1.0, 3.0, line - 4.0), Corners::Capsule, accent);
                ui.painter().text(vec2(left + 8.0, y), &l, s.text());
                y += line;
            }
            if shown < count {
                let l = ui.layout_text(&format!("+{}", count - shown), &small, None);
                ui.painter().text(vec2(left + 8.0, y), &l, s.secondary());
            }
        }
        if let Some((day, twice)) = chosen {
            self.go(day);
            if twice {
                self.write(None);
            }
        }
    }

    /// The events of the chosen day, or those that were found.
    fn list(&mut self, ui: &mut Ui) {
        let names = ui.ctx.theme.words.calendar;
        let searching = !self.search.trim().is_empty();
        let month = names.months[usize::from(self.day.month()) - 1];
        let title = if searching { tr("Search results").to_owned() } else { format!("{} {month} {}", self.day.day(), self.day.year() + names.year_offset) };
        ui.row(|ui| {
            ui.column(ui.available_width() - 44.0, |ui| ui.subheading(title));
            if tool(ui, icons::PLUS, tr("Add event (Ctrl+N)")) {
                self.write(None);
            }
        });
        let shown = if searching { self.events.find(&self.search) } else { self.events.of(self.day).collect() };
        if shown.is_empty() {
            ui.secondary(tr(if searching { "Nothing found." } else { "No events." }));
            return;
        }
        let (mut edit, mut gone) = (None, None);
        Scroll::vertical().id("events").show(ui, |ui| {
            ui.spacing = 4.0;
            for i in shown {
                let item = &self.events.0[i];
                let time = if item.time.is_empty() { tr("All day") } else { &item.time };
                let detail = if searching {
                    format!("{} {} {}  {time}", item.date.day(), names.short_months[usize::from(item.date.month()) - 1], item.date.year() + names.year_offset)
                } else {
                    time.into()
                };
                let row = Row { title: &item.text, detail: &detail, tint: Some(ui.ctx.theme.accent), selected: self.picked == Some(i), ..Row::default() };
                let r = row.show(ui, i).tooltip(ui, &item.text);
                if r.clicked {
                    self.picked = Some(i);
                    if searching {
                        self.day = item.date;
                    }
                }
                if r.double_clicked {
                    edit = Some(i);
                }
                r.context_menu(ui, |ui| {
                    if ui.add(MenuItem::new(tr("Edit…")).icon(icons::PENCIL)).clicked {
                        edit = Some(i);
                    }
                    if ui.add(MenuItem::new(tr("Remove")).icon(icons::TRASH).destructive()).clicked {
                        gone = Some(i);
                    }
                });
            }
        });
        if let Some(i) = gone {
            self.remove(ui, i);
        } else if edit.is_some() {
            self.write(edit);
        }
    }

    fn form(&mut self, ui: &mut Ui) {
        let Some(mut f) = self.form.take() else { return };
        let (mut open, mut done, mut cancel) = (true, false, false);
        ui.modal("event", &mut open, 360.0, |ui| {
            ui.subheading(tr(if f.old.is_some() { "Edit event" } else { "New event" }));
            let r = ui.add(TextField::new(tr("Description"), &mut f.text).name("text").max_length(MAX_TEXT));
            if std::mem::take(&mut f.focus) {
                ui.ctx.set_focus(Some(r.id));
            }
            done |= r.submitted(ui);
            ui.setting(tr("Date"), |ui| DatePicker::new(tr("Date"), &mut f.date).today(today()).show(ui));
            ui.setting(tr("Time"), |ui| {
                let field = TextField::new(tr("All day"), &mut f.time).name("time").width(110.0).max_length(5);
                let r = ui.add(field.accept(|c| c.is_ascii_digit() || c == ':'));
                done |= r.submitted(ui);
            });
            if !f.error.is_empty() {
                Banner::error(f.error.as_str()).show(ui);
            }
            ui.row_right(|ui| {
                cancel = ui.button(tr("Cancel")).clicked;
                done |= ui.prominent_button(tr("Save")).clicked;
            });
        });
        if done {
            match self.take(&f) {
                Ok(()) => return self.go(f.date),
                Err(e) => {
                    log(&format!("refused: {e}"));
                    f.error = e;
                }
            }
        }
        self.form = Some(f).filter(|_| open && !cancel);
    }

    fn take(&mut self, f: &Form) -> Result<(), String> {
        let item = Item::new(f.date, &f.time, &f.text)?;
        let mut new = self.events.clone();
        if let Some(old) = f.old {
            new.0.remove(old);
        }
        new.add(item)?;
        self.change(new);
        log("event added");
        Ok(())
    }
}

impl Program for Calendar {
    fn header(&mut self, ui: &mut Ui) {
        for (icon, name, by) in [(icons::CHEVRON_LEFT, "Back", -1), (icons::CHEVRON_RIGHT, "Forward", 1)] {
            if tool(ui, icon, tr(name)) {
                self.turn(by);
            }
        }
        let narrow = kit::is_narrow(ui);
        if !narrow && ui.button(tr("Today")).clicked {
            self.go(today());
        }
        ui.row_right(|ui| {
            if narrow {
                if tool(ui, icons::CALENDAR, tr("Today")) {
                    self.go(today());
                }
            } else {
                let find = ui.ctx.has_keyboard() && ui.ctx.input.take_shortcut('f');
                let r = ui.add(TextField::new(tr("Find an event"), &mut self.search).search().width(170.0).max_length(MAX_TEXT));
                if find {
                    ui.ctx.set_focus(Some(r.id));
                }
            }
            if narrow {
                let (icon, name) = if self.week { (icons::GRID, "Month") } else { (icons::LIST, "Week") };
                if tool(ui, icon, tr(name)) {
                    self.week = !self.week;
                }
                return;
            }
            let mut view = usize::from(self.week);
            if ui.segmented(&mut view, &[tr("Month"), tr("Week")]).changed {
                self.week = view == 1;
            }
        });
    }

    fn system_event(&mut self, _ctx: &mut Context, e: &abi::Event) -> bool {
        // Takes over what `calendar --add` and the like did meanwhile.
        if e.kind == abi::ev::FOCUS && self.form.is_none() && self.trouble.is_none() {
            let now = Events::load();
            if now != self.events {
                (self.events, self.picked) = (now, None);
                self.undo.clear();
            }
        }
        false
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.keys(ui);
        let names = ui.ctx.theme.words.calendar;
        let narrow = kit::is_narrow(ui);
        if narrow {
            self.search.clear();
        }
        let months = if narrow { names.short_months } else { names.months };
        let title = format!("{} {}", months[usize::from(self.day.month()) - 1], self.day.year() + names.year_offset);
        ui.ctx.command(Command::SetTitle(title));
        if let Some(e) = &self.trouble {
            ui.padded(8.0, |ui| Banner::error(tr("Cannot save")).text(e.as_str()).show(ui));
        }
        let all = ui.available().shrink(8.0);
        let (days, list) = if narrow {
            let h = (0.62 * all.height()).round();
            (rect(all.min.x, all.min.y, all.width(), h), rect(all.min.x + 6.0, all.min.y + h + 6.0, all.width() - 12.0, all.height() - h - 6.0))
        } else {
            let w = (0.28 * all.width()).clamp(220.0, 340.0);
            (rect(all.min.x, all.min.y, all.width() - w - 12.0, all.height()), rect(all.max.x - w, all.min.y, w, all.height()))
        };
        self.days(ui, days);
        ui.at(ui.id().with("list"), list, |ui| ui.clipped(list, |ui| self.list(ui)));
        self.form(ui);
        // The mark of today moves at midnight.
        let left = 86400 - rt::time::local_secs() % 86400;
        ui.ctx.request_repaint_after(std::time::Duration::from_secs(left + 1));
    }
}

fn command(args: &[String]) -> i32 {
    let a = |i: usize| args.get(i).map_or("", String::as_str);
    let rest = |i: usize| args.get(i..).unwrap_or_default().join(" ");
    let Some(date) = parse_date(a(1)) else {
        println!("calendar: {:?} is not a date (YYYY-MM-DD)", a(1));
        log(&format!("refused date {:?}", a(1)));
        return 1;
    };
    let mut events = Events::load();
    match a(0) {
        "--add" => {
            let (time, text) = if parse_time(a(2)).is_some() { (a(2), rest(3)) } else { ("", rest(2)) };
            if let Err(e) = Item::new(date, time, &text).and_then(|i| events.add(i)) {
                println!("calendar: {e}");
                log(&format!("refused: {e}"));
                return 1;
            }
            if let Err(e) = events.save() {
                println!("calendar: cannot save: {e}");
                return 1;
            }
            log(&format!("added an event on {}", a(1)));
            0
        }
        "--list" => {
            let day = events.of(date);
            for i in &events.0[day.clone()] {
                println!("{}\t{}", i.time, i.text);
            }
            log(&format!("{} events on {}", day.len(), a(1)));
            0
        }
        "--remove" => {
            let Some(i) = a(2).parse::<usize>().ok().and_then(|n| events.of(date).nth(n.checked_sub(1)?)) else {
                println!("calendar: no event {:?} on {}", a(2), a(1));
                log("refused to remove a missing event");
                return 1;
            };
            events.0.remove(i);
            if let Err(e) = events.save() {
                println!("calendar: cannot save: {e}");
                return 1;
            }
            log("removed an event");
            0
        }
        _ => {
            println!("usage: calendar [--add YYYY-MM-DD [HH:MM] TEXT | --list YYYY-MM-DD | --remove YYYY-MM-DD N]");
            2
        }
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let args = rt::args();
    if args.first().is_some_and(|a| a.starts_with("--")) {
        std::process::exit(command(&args));
    }
    log("ready");
    let day = today();
    let calendar = Calendar { day, week: false, events: Events::load(), undo: Vec::new(), picked: None, form: None, search: String::new(), trouble: None };
    App::new("Calendar").size(960.0, 640.0).run_program(calendar);
}
