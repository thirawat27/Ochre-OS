//! The windows to write down an entry, an account or a category.

use alovira::prelude::*;
use notes::keep::today;

use crate::book::{Account, Book, Category, Entry, Kind, MAX_NAME, MAX_NOTE, clean};
use crate::money::{Money, is_part, parse, plain};

const WIDTH: f32 = 380.0;

pub enum Done<T> {
    Save(T),
    Cancel,
}

/// Cancel and Save at the end of a form. Adds to what was pressed on the keyboard.
fn buttons(ui: &mut Ui, save: &mut bool) -> bool {
    ui.row_right(|ui| {
        let cancel = ui.button(tr("Cancel")).clicked;
        *save |= ui.prominent_button(tr("Save")).clicked;
        cancel
    })
    .inner
}

pub struct EntryForm {
    old: Option<u64>,
    /// [`Kind`] as a number.
    kind: usize,
    amount: String,
    /// The chosen account, the category for each kind, and the account that a transfer goes to: all
    /// by their places in the lists.
    account: usize,
    category: [usize; 2],
    to: usize,
    date: Date,
    note: String,
    error: &'static str,
    focus: bool,
}

const ALL: [Kind; 3] = [Kind::Expense, Kind::Income, Kind::Transfer];

impl EntryForm {
    /// For a new entry, like the last one.
    pub fn new(b: &Book, date: Date) -> Self {
        let last = b.entries.iter().max_by_key(|e| e.id);
        let account = last.and_then(|e| b.accounts.iter().position(|a| a.id == e.account)).unwrap_or(0);
        let to = usize::from(account == 0);
        Self { old: None, kind: 0, amount: String::new(), account, category: [0; 2], to, date, note: String::new(), error: "", focus: true }
    }

    pub fn of(b: &Book, e: &Entry) -> Self {
        let mut f = Self::new(b, e.date);
        let account = |id| b.accounts.iter().position(|a| a.id == id).unwrap_or(0);
        (f.old, f.kind, f.amount, f.account, f.note) = (Some(e.id), e.kind as usize, plain(e.amount), account(e.account), e.note.clone());
        if e.kind == Kind::Transfer {
            f.to = account(e.other);
        } else {
            f.category[f.kind] = b.categories_of(e.kind).iter().position(|c| c.id == e.other).unwrap_or(0);
        }
        f
    }

    fn entry(&self, b: &Book) -> Result<Entry, &'static str> {
        let amount = parse(&self.amount).filter(|m| *m > 0).ok_or("Type an amount, such as 120 or 1,250.50.")?;
        let account = b.accounts.get(self.account).ok_or("Choose an account.")?.id;
        let kind = ALL[self.kind];
        let other = match kind {
            Kind::Transfer => b.accounts.get(self.to).map(|a| a.id).filter(|to| *to != account).ok_or("Choose two different accounts.")?,
            _ => b.categories_of(kind).get(self.category[self.kind]).ok_or("Choose a category.")?.id,
        };
        Ok(Entry { id: 0, date: self.date, kind, amount, account, other, note: clean(&self.note, MAX_NOTE) })
    }

    pub fn show(&mut self, ui: &mut Ui, b: &Book) -> Option<Done<(Entry, Option<u64>)>> {
        let (mut open, mut save, mut cancel) = (true, false, false);
        ui.modal("entry", &mut open, WIDTH, |ui| {
            ui.spacing = 6.0;
            ui.subheading(tr(if self.old.is_some() { "Edit entry" } else { "New entry" }));
            ui.space(2.0);
            if ui.segmented(&mut self.kind, &ALL.map(Kind::name)).changed {
                self.error = "";
            }
            ui.space(2.0);
            let width = ui.available_width();
            let amount = TextField::new(tr("Amount"), &mut self.amount).prefix(b.sign()).accept(is_part).max_length(20).width(width).error(tr(self.error));
            let r = ui.add(amount);
            if std::mem::take(&mut self.focus) {
                ui.ctx.set_focus(Some(r.id));
            }
            save |= r.submitted(ui);
            let kind = ALL[self.kind];
            let accounts: Vec<&str> = b.accounts.iter().map(|a| a.name.as_str()).collect();
            let choose = |ui: &mut Ui, name: &str, at: &mut usize, options: &[&str]| {
                ui.setting(name, |ui| ui.combo_sized(name, at, options, 200.0));
            };
            if kind == Kind::Transfer {
                choose(ui, tr("From account"), &mut self.account, &accounts);
                choose(ui, tr("To account"), &mut self.to, &accounts);
            } else {
                let categories: Vec<&str> = b.categories_of(kind).iter().map(|c| c.name.as_str()).collect();
                choose(ui, tr("Category"), &mut self.category[self.kind], &categories);
                choose(ui, tr("Account"), &mut self.account, &accounts);
            }
            ui.setting(tr("Date"), |ui| DatePicker::new(tr("Date"), &mut self.date).today(today()).width(200.0).show(ui));
            let r = ui.add(TextField::new(tr("Note"), &mut self.note).max_length(MAX_NOTE).width(width));
            save |= r.submitted(ui);
            ui.space(4.0);
            cancel = buttons(ui, &mut save);
        });
        if save {
            match self.entry(b) {
                Ok(e) => return Some(Done::Save((e, self.old))),
                Err(e) => (self.error, self.focus) = (e, true),
            }
        }
        (cancel || !open).then_some(Done::Cancel)
    }
}

/// An account or a category that gets a name.
#[derive(Clone, Copy, PartialEq)]
pub enum Named {
    NewAccount,
    Account(u32),
    /// Whether it is one for income.
    NewCategory(bool),
    Category(u32),
}

pub struct NameForm {
    what: Named,
    name: String,
    /// What was in an account at first.
    opening: String,
    error: &'static str,
    focus: bool,
}

impl NameForm {
    pub fn new(b: &Book, what: Named) -> Self {
        let (name, opening) = match what {
            Named::Account(id) => b.accounts.iter().find(|a| a.id == id).map(|a| (a.name.clone(), plain(a.opening))).unwrap_or_default(),
            Named::Category(id) => (b.category(id).into(), String::new()),
            _ => Default::default(),
        };
        Self { what, name, opening, error: "", focus: true }
    }

    /// The book with the new name in it.
    fn book(&self, b: &Book) -> Result<Book, &'static str> {
        let name = clean(&self.name, MAX_NAME);
        if name.is_empty() {
            return Err("Type a name.");
        }
        let opening: Money = if self.opening.trim().is_empty() { 0 } else { parse(&self.opening).ok_or("This is not an amount.")? };
        let mut b = b.clone();
        let taken = match self.what {
            Named::NewAccount => b.accounts.iter().any(|a| a.name == name),
            Named::Account(id) => b.accounts.iter().any(|a| a.name == name && a.id != id),
            Named::NewCategory(income) => b.categories.iter().any(|c| c.name == name && c.income == income),
            Named::Category(id) => {
                let income = b.categories.iter().any(|c| c.id == id && c.income);
                b.categories.iter().any(|c| c.name == name && c.income == income && c.id != id)
            }
        };
        if taken {
            return Err("There is one with this name already.");
        }
        match self.what {
            Named::NewAccount => {
                let id = b.accounts.iter().map(|a| a.id).max().map_or(Some(1), |i| i.checked_add(1)).ok_or("There is no room for more.")?;
                b.accounts.push(Account { id, name, opening });
            }
            Named::NewCategory(income) => {
                let id = b.categories.iter().map(|c| c.id).max().map_or(Some(1), |i| i.checked_add(1)).ok_or("There is no room for more.")?;
                b.categories.push(Category { id, name, income });
            }
            Named::Account(id) => b.accounts.iter_mut().filter(|a| a.id == id).for_each(|a| (a.name, a.opening) = (name.clone(), opening)),
            Named::Category(id) => b.categories.iter_mut().filter(|c| c.id == id).for_each(|c| c.name.clone_from(&name)),
        }
        Ok(b)
    }

    pub fn show(&mut self, ui: &mut Ui, b: &Book) -> Option<Done<Book>> {
        let (mut open, mut save, mut cancel) = (true, false, false);
        let title = match self.what {
            Named::NewAccount => "New account",
            Named::Account(_) => "Edit account",
            Named::NewCategory(_) => "New category",
            Named::Category(_) => "Edit category",
        };
        ui.modal("name", &mut open, WIDTH, |ui| {
            ui.subheading(tr(title));
            let width = ui.available_width();
            let r = ui.add(TextField::new(tr("Name"), &mut self.name).max_length(MAX_NAME).width(width).error(tr(self.error)));
            if std::mem::take(&mut self.focus) {
                ui.ctx.set_focus(Some(r.id));
            }
            save |= r.submitted(ui);
            if matches!(self.what, Named::NewAccount | Named::Account(_)) {
                ui.setting(tr("Money in it at first"), |ui| {
                    let field = TextField::new("0.00", &mut self.opening).name(tr("Money in it at first")).prefix(b.sign());
                    save |= ui.add(field.accept(is_part).max_length(20).width(160.0)).submitted(ui);
                });
            }
            cancel = buttons(ui, &mut save);
        });
        if save {
            match self.book(b) {
                Ok(b) => return Some(Done::Save(b)),
                Err(e) => (self.error, self.focus) = (e, true),
            }
        }
        (cancel || !open).then_some(Done::Cancel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_needs_all_of_its_parts() {
        let b = Book::default();
        let day = Date::new(2026, 12, 24).unwrap();
        let mut f = EntryForm::new(&b, day);
        for bad in ["", "0", "-5", "x"] {
            f.amount = bad.into();
            assert!(f.entry(&b).is_err(), "{bad:?}");
        }
        f.amount = "1,250.50".into();
        let e = f.entry(&b).unwrap();
        assert_eq!((e.amount, e.kind, e.account, e.other), (125_050, Kind::Expense, 1, 1));
        f.kind = Kind::Transfer as usize;
        assert_eq!(f.entry(&b).unwrap().other, 2);
        f.to = f.account;
        assert!(f.entry(&b).is_err());
    }

    #[test]
    fn an_entry_can_be_edited() {
        let b = Book::default();
        let e = Entry { id: 7, date: Date::new(2026, 1, 2).unwrap(), kind: Kind::Income, amount: 5, account: 2, other: 9, note: "x".into() };
        let f = EntryForm::of(&b, &e);
        assert_eq!((f.old, f.entry(&b)), (Some(7), Ok(Entry { id: 0, ..e })));
    }

    #[test]
    fn names_are_there_once() {
        let b = Book::default();
        let mut f = NameForm::new(&b, Named::NewAccount);
        assert!(f.book(&b).is_err());
        f.name.clone_from(&b.accounts[0].name);
        assert!(f.book(&b).is_err());
        (f.name, f.opening) = ("Savings".into(), "-1.5".into());
        let new = f.book(&b).unwrap();
        assert_eq!((new.accounts[2].id, new.accounts[2].opening), (3, -150));
        // Keeping its own name is no clash.
        assert!(NameForm::new(&b, Named::Category(1)).book(&b).is_ok());
    }
}
