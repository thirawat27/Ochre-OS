//! The page to write a person down.

use alovira::prelude::*;
use alovira::{icons, kit};

use crate::person::{Birthday, MAX_LINES, MAX_LONG, MAX_TEXT, Person};

/// The id of a person who is not in the list yet.
pub const NEW: u64 = u64::MAX;

pub enum Done {
    Save(Box<Person>),
    Cancel,
}

pub struct Form {
    person: Person,
    /// Day, month (0 is none) and year as they are written. The year is one of the calendar that
    /// the user has.
    day: String,
    month: usize,
    year: String,
    offset: i32,
    /// What was there at first.
    before: (Person, String, usize, String),
    focus: bool,
    error: &'static str,
    wrong_day: &'static str,
    asking: bool,
}

/// One empty line at the end takes the next number.
fn with_room(lines: &mut Vec<String>) {
    lines.dedup_by(|a, b| a.is_empty() && b.is_empty());
    if lines.len() < MAX_LINES && lines.last().is_none_or(|l| !l.is_empty()) {
        lines.push(String::new());
    }
}

impl Form {
    pub fn new(p: Option<&Person>, names: &CalendarNames) -> Self {
        let mut person = p.cloned().unwrap_or(Person { id: NEW, ..Person::default() });
        with_room(&mut person.phones);
        with_room(&mut person.mails);
        let b = person.birthday;
        let day = b.map_or(String::new(), |b| b.day.to_string());
        let month = b.map_or(0, |b| usize::from(b.month));
        let year = b.and_then(|b| b.year).map_or(String::new(), |y| (y + names.year_offset).to_string());
        let before = (person.clone(), day.clone(), month, year.clone());
        Self { person, day, month, year, offset: names.year_offset, before, focus: true, error: "", wrong_day: "", asking: false }
    }

    pub fn is_changed(&self) -> bool {
        let same = |a: &Person, b: &Person| a.clone().cleaned() == b.clone().cleaned();
        let (p, day, month, year) = &self.before;
        !(same(p, &self.person) && *day == self.day && *month == self.month && *year == self.year)
    }

    /// Asks whether to lose what was written.
    pub fn ask(&mut self) {
        self.asking = true;
    }

    fn birthday(&self) -> Result<Option<Birthday>, &'static str> {
        if self.day.is_empty() && self.month == 0 && self.year.is_empty() {
            return Ok(None);
        }
        let year = if self.year.is_empty() { Some(None) } else { self.year.parse::<i32>().ok().map(|y| Some(y - self.offset)) };
        let made = year.and_then(|y| Birthday::new(y, self.month as u8, self.day.parse().ok()?));
        made.map(Some).ok_or("This day does not exist. The year may be left out.")
    }

    fn done(&mut self) -> Option<Done> {
        let birthday = self.birthday();
        self.wrong_day = birthday.err().unwrap_or("");
        let p = Person { birthday: birthday.ok()?, ..self.person.clone() }.cleaned();
        self.error = if p.title().is_empty() { "A contact needs a name, a number or an e-mail address." } else { "" };
        self.error.is_empty().then(|| Done::Save(Box::new(p)))
    }

    pub fn show(&mut self, ui: &mut Ui) -> Option<Done> {
        const FOOT: f32 = 60.0;
        let (mut save, mut cancel) = (false, false);
        if ui.ctx.has_keyboard() {
            save = ui.ctx.input.take_shortcut('s');
            cancel = ui.ctx.take_escape();
        }
        let all = ui.area();
        let id = ui.id();
        ui.at(id.with("fields"), rect(all.min.x, all.min.y, all.width(), all.height() - FOOT), |ui| {
            Scroll::vertical().id("fields").content_width(kit::PAGE).show(ui, |ui| {
                ui.padded(24.0, |ui| {
                    ui.spacing = 12.0;
                    ui.heading(tr(if self.person.id == NEW { "New contact" } else { "Edit contact" }));
                    save |= self.fields(ui);
                });
            });
        });
        ui.at(id.with("foot"), rect(all.min.x, all.max.y - FOOT, all.width(), FOOT), |ui| {
            ui.centered(kit::PAGE, |ui| {
                ui.padded(Insets::symmetric(24.0, 12.0), |ui| {
                    ui.row_right(|ui| {
                        cancel |= ui.button(tr("Cancel")).clicked;
                        save |= ui.prominent_button(tr("Save")).clicked;
                    });
                });
            });
        });
        if cancel && self.is_changed() {
            self.asking = true;
        } else if cancel {
            return Some(Done::Cancel);
        }
        if self.asking {
            let answer = ui.alert(&mut self.asking, tr("Discard the changes?"), tr("What you have written is lost."), &[tr("Discard"), tr("Keep editing")]);
            if answer == Some(0) {
                return Some(Done::Cancel);
            }
        }
        if save { self.done() } else { None }
    }

    /// Returns whether Enter was pressed in a field of one line.
    fn fields(&mut self, ui: &mut Ui) -> bool {
        let p = &mut self.person;
        let width = ui.available_width();
        let mut enter = false;
        let r = ui.add(TextField::new(tr("Name"), &mut p.name).icon(icons::USER).width(width).max_length(MAX_TEXT).error(tr(self.error)));
        if std::mem::take(&mut self.focus) {
            ui.ctx.set_focus(Some(r.id));
        }
        enter |= r.submitted(ui);
        let r = ui.add(TextField::new(tr("Company"), &mut p.company).icon(icons::BRIEFCASE).width(width).max_length(MAX_TEXT));
        enter |= r.submitted(ui);
        for (icon, hint, lines) in [(icons::PHONE, "Phone", &mut p.phones), (icons::MAIL, "E-mail", &mut p.mails)] {
            for (i, line) in lines.iter_mut().enumerate() {
                let name = format!("{} {}", tr(hint), i + 1);
                let hint = tr(if i == 0 { hint } else { "Another one" });
                let field = TextField::new(hint, line).name(name).icon(icon).width(width).max_length(MAX_TEXT);
                enter |= ui.add(field).submitted(ui);
            }
            with_room(lines);
        }
        ui.caption(tr("Birthday"));
        ui.row(|ui| {
            let months = ui.ctx.theme.words.calendar.months;
            let options: Vec<&str> = std::iter::once(tr("Month")).chain(months).collect();
            let day = TextField::new(tr("Day"), &mut self.day).width(70.0).max_length(2).accept(|c| c.is_ascii_digit());
            enter |= ui.add(day).submitted(ui);
            ui.combo_sized(tr("Month"), &mut self.month, &options, 140.0);
            let year = TextField::new(tr("Year"), &mut self.year).width(90.0).max_length(4).accept(|c| c.is_ascii_digit());
            enter |= ui.add(year).submitted(ui);
        });
        if !self.wrong_day.is_empty() {
            Banner::error(tr(self.wrong_day)).show(ui);
        }
        ui.add(TextField::new(tr("Address"), &mut p.address).rows(3).width(width).max_length(MAX_LONG));
        ui.add(TextField::new(tr("Note"), &mut p.note).rows(3).width(width).max_length(MAX_LONG));
        enter
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_form_gives_back_the_person() {
        let p = Person { id: 3, name: "A".into(), phones: vec!["1".into()], birthday: Birthday::new(Some(1990), 5, 17), ..Person::default() };
        let mut f = Form::new(Some(&p), &CalendarNames::THAI);
        assert_eq!((f.year.as_str(), f.person.phones.len()), ("2533", 2));
        assert!(!f.is_changed() && matches!(f.done(), Some(Done::Save(q)) if *q == p));
        f.day = "31".into();
        f.month = 6;
        assert!(f.is_changed() && f.done().is_none() && !f.wrong_day.is_empty());
        (f.day, f.month, f.year) = (String::new(), 0, String::new());
        assert!(matches!(f.done(), Some(Done::Save(q)) if q.birthday.is_none()));
        let mut empty = Form::new(None, &CalendarNames::ENGLISH);
        assert!(!empty.is_changed() && empty.done().is_none() && !empty.error.is_empty());
    }
}
