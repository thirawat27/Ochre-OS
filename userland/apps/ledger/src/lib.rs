//! Money Book: what comes in and what goes out, in accounts and categories, kept in
//! `/home/.ledger`. All amounts are whole numbers of hundredths.
//!
//! From a terminal: `ledger --balance`, `ledger --export FILE.csv`.

mod book;
mod forms;
mod money;

use abi::ev;
use alovira::prelude::*;
use alovira::{FileDialog, Key, icons, kit};
use notepad::parts::{Row, more, tool};
use notepad::words;
use notes::keep::{Kept, day_text, today};

use book::{Book, Entry, FILE, Kind, MAX_ENTRIES, MAX_NAMES, csv, month_of};
use forms::{Done, EntryForm, NameForm, Named};
use money::{CURRENCIES, Money, text};

/// Months that the chart shows.
const MONTHS: usize = 6;

fn log(s: &str) {
    rt::log(&format!("ledger: {s}"));
}

fn keep() -> Kept<Book> {
    Kept::new("ledger", FILE, book::read, book::write)
}

const PAGES: [(Icon, &str); 4] = [(icons::BAR_CHART, "Overview"), (icons::LIST, "Entries"), (icons::WALLET, "Accounts"), (icons::TAG, "Categories")];

struct Ledger {
    kept: Kept<Book>,
    page: usize,
    month: Date,
    search: String,
    find_now: bool,
    /// A text field had the keyboard in the last frame.
    typing: bool,
    picked: Option<u64>,
    /// The list goes to the chosen entry.
    reveal: bool,
    entry: Option<EntryForm>,
    name: Option<NameForm>,
    /// Something could not be done: title and text.
    told: Option<(String, String)>,
}

/// A line in the list of entries.
#[derive(Clone, Copy)]
enum Line {
    Day(Date),
    Entry(usize),
}

impl Ledger {
    fn new() -> Self {
        let kept = keep();
        log(&format!("ready with {} entries", kept.now.entries.len()));
        Self {
            kept,
            page: 0,
            month: month_of(today()),
            search: String::new(),
            find_now: false,
            typing: false,
            picked: None,
            reveal: false,
            entry: None,
            name: None,
            told: None,
        }
    }

    fn turn(&mut self, by: i32) {
        let to = self.month.add_months(by);
        if (1900..=2200).contains(&to.year()) {
            (self.month, self.picked) = (to, None);
        }
    }

    fn change(&mut self, f: impl FnOnce(&mut Book)) {
        let mut new = self.kept.now.clone();
        f(&mut new);
        self.kept.change(new);
    }

    fn add(&mut self, ui: &mut Ui) {
        if self.kept.now.entries.len() >= MAX_ENTRIES {
            ui.toast(tr("The book is full. Export it and remove old entries."));
            return;
        }
        // Today, or the first day of another month that one looks at.
        let day = if self.month == month_of(today()) { today() } else { self.month };
        self.entry = Some(EntryForm::new(&self.kept.now, day));
    }

    fn edit(&mut self, id: u64) {
        self.entry = self.kept.now.entries.iter().find(|e| e.id == id).map(|e| EntryForm::of(&self.kept.now, e));
    }

    fn remove(&mut self, ui: &mut Ui, id: u64) {
        let lines = self.lines();
        let ids: Vec<u64> = lines.iter().filter_map(|l| if let Line::Entry(i) = l { Some(self.kept.now.entries[*i].id) } else { None }).collect();
        let at = ids.iter().position(|i| *i == id);
        self.change(|b| b.entries.retain(|e| e.id != id));
        self.picked = at.and_then(|i| ids.get(i + 1).or(ids.get(i.checked_sub(1)?))).copied();
        ui.toast(tr("Removed. Ctrl+Z brings it back."));
    }

    /// The entries that the list shows, with a line for each day.
    fn lines(&self) -> Vec<Line> {
        let b = &self.kept.now;
        let places: Vec<usize> = if self.search.trim().is_empty() {
            (0..b.entries.len()).filter(|i| month_of(b.entries[*i].date) == self.month).collect()
        } else {
            b.find(&self.search)
        };
        let mut lines = Vec::new();
        let mut day = None;
        for i in places {
            let date = b.entries[i].date;
            if day.replace(date) != Some(date) {
                lines.push(Line::Day(date));
            }
            lines.push(Line::Entry(i));
        }
        lines
    }

    fn ask_export(&self, ui: &mut Ui, all: bool) {
        let date = book::date_text(self.month);
        let name = if all { "money-book.csv".into() } else { format!("money-{}.csv", &date[..7]) };
        let ask = FileDialog::save(if all { "all" } else { "month" }).title(tr("Export")).kind("CSV", &["csv"]);
        ui.ctx.choose_files(ask.starts_in("/home/Documents").file_name(name));
    }

    fn files(&mut self, ui: &mut Ui) {
        for name in ["all", "month"] {
            let Some(path) = ui.ctx.chosen_files(name).and_then(|f| f.into_iter().next()) else { continue };
            let b = &self.kept.now;
            let entries = if name == "all" { &b.entries[..] } else { b.of_month(self.month) };
            match std::fs::write(&path, csv(b, entries)) {
                Ok(()) => {
                    log(&format!("exported {} entries", entries.len()));
                    ui.toast(format!("{} {}", tr("Saved as"), path.display()));
                }
                Err(e) => self.told = Some((tr("Cannot save").into(), format!("{}\n{e}", path.display()))),
            }
        }
    }

    fn keys(&mut self, ui: &mut Ui) {
        if !ui.ctx.has_keyboard() || self.entry.is_some() || self.name.is_some() || self.kept.is_broken() {
            return;
        }
        if ui.ctx.input.take_shortcut('n') {
            self.add(ui);
        }
        if ui.ctx.input.take_shortcut('f') {
            (self.page, self.find_now) = (1, true);
        }
        for (key, by) in [(Key::PageUp, -1), (Key::PageDown, 1)] {
            if self.page < 2 && ui.ctx.input.take_key(key) {
                self.turn(by);
            }
        }
        if self.page == 1 {
            self.list_keys(ui);
        }
        if !self.typing && ui.ctx.input.take_shortcut('z') {
            self.kept.undo();
        }
    }

    fn list_keys(&mut self, ui: &mut Ui) {
        if (self.picked.is_some() || !self.search.is_empty()) && ui.ctx.take_escape() && self.picked.take().is_none() {
            self.search.clear();
        }
        let steps: Vec<isize> = [(Key::Down, 1), (Key::Up, -1)].into_iter().filter(|(k, _)| ui.ctx.input.take_key(*k)).map(|s| s.1).collect();
        if !steps.is_empty() {
            let lines = self.lines();
            let ids: Vec<u64> = lines.iter().filter_map(|l| if let Line::Entry(i) = l { Some(self.kept.now.entries[*i].id) } else { None }).collect();
            let here = ids.iter().position(|i| Some(*i) == self.picked);
            for by in steps {
                let to = here.map_or(0, |i| i.saturating_add_signed(by).min(ids.len().saturating_sub(1)));
                (self.picked, self.reveal) = (ids.get(to).copied(), true);
            }
        }
        let Some(id) = self.picked.filter(|_| !self.typing) else { return };
        if ui.ctx.input.take_key(Key::Enter) {
            self.edit(id);
        } else if ui.ctx.input.take_key(Key::Delete) {
            self.remove(ui, id);
        }
    }

    /// The month, with buttons to go to others.
    fn month_row(&mut self, ui: &mut Ui) {
        let names = ui.ctx.theme.words.calendar;
        if tool(ui, icons::CHEVRON_LEFT, tr("Month before")) {
            self.turn(-1);
        }
        if tool(ui, icons::CHEVRON_RIGHT, tr("Next month")) {
            self.turn(1);
        }
        ui.subheading(month_name(&names, self.month));
        let now = month_of(today());
        if self.month != now && ui.add(Button::new(tr("This month")).small()).clicked {
            (self.month, self.picked) = (now, None);
        }
        // The header of a narrow window has no room for it.
        if kit::is_narrow(ui) {
            ui.row_right(|ui| self.export_menu(ui));
        }
    }

    fn export_menu(&self, ui: &mut Ui) {
        more(ui, tr("More"), 230.0, |ui| {
            ui.enabled(!self.kept.now.entries.is_empty(), |ui| {
                for (name, all) in [("Export this month (CSV)…", false), ("Export everything (CSV)…", true)] {
                    if ui.add(MenuItem::new(tr(name)).icon(icons::UPLOAD)).clicked {
                        self.ask_export(ui, all);
                    }
                }
            });
        });
    }

    fn overview(&mut self, ui: &mut Ui) {
        Scroll::vertical().id("overview").content_width(760.0).show(ui, |ui| {
            ui.padded(if kit::is_narrow(ui) { 14.0 } else { 24.0 }, |ui| {
                ui.spacing = 14.0;
                ui.row(|ui| self.month_row(ui));
                let b = &self.kept.now;
                let (income, expense) = b.sums(self.month);
                let s = ui.surface;
                ui.column(ui.available_width(), |ui| {
                    ui.spacing = 2.0;
                    ui.secondary(tr("Left over this month"));
                    let words = text(income - expense, b.sign());
                    let size = fitting(ui, &words, 40.0);
                    ui.text(&words, &TextStyle::new(size).weight(Weight::Bold), s.text());
                });
                let theme = &ui.ctx.theme;
                let ways = [(icons::ARROW_DOWN_LEFT, "Income", income, theme.success), (icons::ARROW_UP_RIGHT, "Expenses", expense, theme.danger)];
                ui.grid(2, 12.0, |ui, i| {
                    let (icon, name, sum, color) = ways[i];
                    figure(ui, icon, tr(name), &text(sum, b.sign()), color);
                });
                self.chart(ui);
                self.spent(ui);
            });
        });
    }

    /// Income and expenses of the last months. Only here do amounts become inexact, to be drawn.
    fn chart(&self, ui: &mut Ui) {
        let b = &self.kept.now;
        let names = ui.ctx.theme.words.calendar;
        let months: Vec<Date> = (0..MONTHS as i32).rev().map(|n| self.month.add_months(-n)).collect();
        let sums: Vec<(Money, Money)> = months.iter().map(|m| b.sums(*m)).collect();
        if sums.iter().all(|s| *s == (0, 0)) {
            return;
        }
        let drawn = |m: Money| (m as f64 / 100.0) as f32;
        let income: Vec<f32> = sums.iter().map(|s| drawn(s.0)).collect();
        let expense: Vec<f32> = sums.iter().map(|s| drawn(s.1)).collect();
        let labels: Vec<&str> = months.iter().map(|m| names.short_months[usize::from(m.month()) - 1]).collect();
        let (good, bad) = (ui.ctx.theme.success, ui.ctx.theme.danger);
        ui.section(tr("Six months"), |ui| {
            let chart = Chart::new(tr("Six months")).bars(tr("Income"), &income).color(good).bars(tr("Expenses"), &expense).color(bad);
            ui.add(chart.labels(&labels).height(210.0).unit(format!(" {}", b.sign())).decimals(0));
        });
    }

    fn spent(&mut self, ui: &mut Ui) {
        let b = &self.kept.now;
        let spent = b.spent(self.month);
        let all: Money = spent.iter().map(|c| c.1).sum();
        if spent.is_empty() {
            let text = if b.entries.is_empty() {
                "Write down what you spend and what you earn, and see here where it goes."
            } else {
                "Nothing was spent in this month."
            };
            let mut add = false;
            ui.section(tr("Expenses by category"), |ui| {
                ui.secondary(words::spaced(tr(text)));
                add = ui.add(Button::new(tr("New entry")).icon(icons::PLUS)).clicked;
            });
            if add {
                self.add(ui);
            }
            return;
        }
        let mut chosen = None;
        ui.section(tr("Expenses by category"), |ui| {
            ui.spacing = 6.0;
            for (c, sum) in &spent {
                let share = (i128::from(*sum) * 1000 / i128::from(all)) as u32;
                let end = format!("{}   {}.{} %", text(*sum, b.sign()), share / 10, share % 10);
                ui.keyed(c.id, |ui| {
                    if (Row { title: &c.name, end: &end, ..Row::default() }).show(ui, c.id).tooltip(ui, tr("Show the entries")).clicked {
                        chosen = Some(c.name.clone());
                    }
                    ui.padded(Insets::symmetric(12.0, 0.0), |ui| {
                        let width = ui.available_width();
                        ui.add(Progress::new(c.name.as_str(), share as f32 / 1000.0).width(width).height(6.0).tint(ui.ctx.theme.danger));
                    });
                });
            }
        });
        if let Some(name) = chosen {
            (self.page, self.search) = (1, format!("{name} {}", &book::date_text(self.month)[..7]));
            ui.ctx.request_repaint();
        }
    }

    fn search_field(&mut self, ui: &mut Ui, width: f32) {
        let r = ui.add(TextField::new(tr("Search in all months"), &mut self.search).search().width(width).max_length(100));
        if std::mem::take(&mut self.find_now) {
            ui.ctx.set_focus(Some(r.id));
        }
        self.typing |= r.focused;
    }

    fn entries(&mut self, ui: &mut Ui) {
        let all = ui.available().shrink(12.0);
        let narrow = kit::is_narrow(ui);
        let id = ui.id();
        let searching = !self.search.trim().is_empty();
        let lines = self.lines();
        let head = ui.at(id.with("head"), all, |ui| {
            if narrow {
                self.search_field(ui, all.width());
                if !searching {
                    ui.row(|ui| self.month_row(ui));
                }
            } else {
                ui.row(|ui| {
                    self.search_field(ui, 240.0);
                    if !searching {
                        self.month_row(ui);
                    }
                });
            }
        });
        let list = rect(all.min.x, head.rect.max.y + 8.0, all.width(), all.max.y + 12.0 - head.rect.max.y - 8.0);
        let mut did = None;
        ui.at(id.with("list"), list, |ui| {
            if lines.is_empty() {
                if searching {
                    if kit::empty(ui, icons::SEARCH, tr("Nothing found."), "", Some(tr("Show all"))) {
                        self.search.clear();
                    }
                } else if kit::empty(ui, icons::LIST, tr("No entries in this month"), tr("Write down what you spent or earned."), Some(tr("New entry"))) {
                    self.add(ui);
                }
                return;
            }
            ui.spacing = 2.0;
            let b = &self.kept.now;
            let names = ui.ctx.theme.words.calendar;
            let scroll = Scroll::vertical().id("entries").insets(0.0, 76.0);
            let is_picked = |l: &Line| matches!(l, Line::Entry(i) if Some(b.entries[*i].id) == self.picked);
            if let Some(i) = lines.iter().position(is_picked).filter(|_| std::mem::take(&mut self.reveal)) {
                // A little above it, so that one sees what comes before.
                scroll.scroll_to_item(ui, i.saturating_sub(4));
            }
            let key = |i: usize| match lines[i] {
                Line::Day(d) => (d.days(), 0),
                Line::Entry(i) => (i64::MIN, b.entries[i].id),
            };
            scroll.show_items(ui, 48.0, lines.len(), key, |ui, i| match lines[i] {
                Line::Day(d) => {
                    ui.space(8.0);
                    ui.padded(Insets::symmetric(12.0, 4.0), |ui| ui.secondary(format!("{} {}", names.weekdays[usize::from(d.weekday())], day_text(&names, d))));
                }
                Line::Entry(i) => {
                    let e = &b.entries[i];
                    if let Some(act) = entry_row(ui, b, e, Some(e.id) == self.picked) {
                        did = Some((e.id, act));
                    }
                }
            });
        });
        let picked = self.picked.filter(|id| lines.iter().any(|l| matches!(l, Line::Entry(i) if self.kept.now.entries[*i].id == *id)));
        kit::shelf(ui, picked.is_some(), |ui| {
            for (icon, name, act) in [(icons::PENCIL, "Edit", Act::Edit), (icons::TRASH, "Remove", Act::Remove)] {
                if ui.add(Button::new(tr(name)).icon(icon).plain()).clicked {
                    did = picked.map(|id| (id, act));
                }
            }
        });
        if let Some((id, act)) = did {
            self.picked = Some(id);
            match act {
                Act::Pick => {}
                Act::Edit => self.edit(id),
                Act::Remove => self.remove(ui, id),
            }
            ui.ctx.request_repaint();
        }
    }

    fn accounts(&mut self, ui: &mut Ui) {
        let mut asked = None;
        let mut currency = self.kept.now.currency;
        kit::page(ui, "accounts", tr("Accounts"), |ui| {
            let b = &self.kept.now;
            ui.column(ui.available_width(), |ui| {
                ui.spacing = 2.0;
                ui.secondary(tr("All together"));
                let words = text(b.total(), b.sign());
                let (size, ink) = (fitting(ui, &words, 32.0), ui.surface.text());
                ui.text(&words, &TextStyle::new(size).weight(Weight::Bold), ink);
            });
            ui.card(|ui| {
                ui.spacing = 2.0;
                for a in &b.accounts {
                    let row = Row { icon: Some(icons::WALLET), title: &a.name, end: &text(b.balance(a), b.sign()), ..Row::default() };
                    if let Some(act) = named_row(ui, &row, a.id) {
                        asked = Some((Named::Account(a.id), act));
                    }
                }
                if b.accounts.len() < MAX_NAMES && ui.add(Button::new(tr("New account")).icon(icons::PLUS).plain()).clicked {
                    asked = Some((Named::NewAccount, Act::Edit));
                }
            });
            ui.setting(tr("Currency"), |ui| {
                let options = CURRENCIES.map(|(code, sign)| format!("{code}  {sign}"));
                ui.combo_sized(tr("Currency"), &mut currency, &options, 130.0);
            });
            ui.caption(words::spaced(tr("Another currency changes only the sign. Amounts are not converted.")));
        });
        if currency != self.kept.now.currency {
            self.change(|b| b.currency = currency);
        }
        self.answer(ui, asked);
    }

    fn categories(&mut self, ui: &mut Ui) {
        let mut asked = None;
        kit::page(ui, "categories", tr("Categories"), |ui| {
            let b = &self.kept.now;
            for (kind, title) in [(Kind::Expense, "Expenses"), (Kind::Income, "Income")] {
                ui.section(tr(title), |ui| {
                    ui.spacing = 2.0;
                    for c in b.categories_of(kind) {
                        let row = Row { icon: Some(icons::TAG), title: &c.name, ..Row::default() };
                        if let Some(act) = named_row(ui, &row, c.id) {
                            asked = Some((Named::Category(c.id), act));
                        }
                    }
                    if b.categories.len() < MAX_NAMES && ui.add(Button::new(tr("New category")).icon(icons::PLUS).plain()).clicked {
                        asked = Some((Named::NewCategory(kind == Kind::Income), Act::Edit));
                    }
                });
            }
        });
        self.answer(ui, asked);
    }

    /// Opens the form for an account or a category, or removes it.
    fn answer(&mut self, ui: &mut Ui, asked: Option<(Named, Act)>) {
        let Some((what, act)) = asked else { return };
        if act == Act::Remove {
            let b = &self.kept.now;
            let why = match what {
                Named::Account(id) if b.account_is_used(id) => "There are entries with it. Change or remove them first.",
                Named::Category(id) if b.category_is_used(id) => "There are entries with it. Change or remove them first.",
                Named::Account(_) if b.accounts.len() == 1 => "One account has to stay.",
                Named::Category(id)
                    if b.categories.iter().filter(|c| Some(c.income) == b.categories.iter().find(|o| o.id == id).map(|o| o.income)).count() == 1 =>
                {
                    "One category of each kind has to stay."
                }
                _ => "",
            };
            if !why.is_empty() {
                self.told = Some((tr("It cannot be removed").into(), tr(why).into()));
                return;
            }
            self.change(|b| match what {
                Named::Account(id) => b.accounts.retain(|a| a.id != id),
                Named::Category(id) => b.categories.retain(|c| c.id != id),
                Named::NewAccount | Named::NewCategory(_) => {}
            });
            ui.toast(tr("Removed. Ctrl+Z brings it back."));
        } else {
            self.name = Some(NameForm::new(&self.kept.now, what));
        }
        ui.ctx.request_repaint();
    }

    fn dialogs(&mut self, ui: &mut Ui) {
        if let Some(f) = &mut self.entry {
            match f.show(ui, &self.kept.now) {
                Some(Done::Cancel) => self.entry = None,
                Some(Done::Save((e, old))) => {
                    self.entry = None;
                    self.month = month_of(e.date);
                    self.change(|b| b.put(e, old));
                    log(if old.is_some() { "changed an entry" } else { "added an entry" });
                }
                None => {}
            }
        }
        if let Some(f) = &mut self.name {
            match f.show(ui, &self.kept.now) {
                Some(Done::Cancel) => self.name = None,
                Some(Done::Save(new)) => {
                    self.name = None;
                    self.kept.change(new);
                }
                None => {}
            }
        }
        if let Some((title, text)) = &self.told {
            let mut open = true;
            if ui.alert(&mut open, title, text, &[tr("OK")]).is_some() || !open {
                self.told = None;
            }
        }
    }
}

/// What the user does with a row.
#[derive(Clone, Copy, PartialEq)]
enum Act {
    Pick,
    Edit,
    Remove,
}

fn month_name(names: &CalendarNames, m: Date) -> String {
    format!("{} {}", names.months[usize::from(m.month()) - 1], m.year() + names.year_offset)
}

/// The size at which a bold line fits, at most `size`.
fn fitting(ui: &mut Ui, words: &str, size: f32) -> f32 {
    let width = ui.layout_text(words, &TextStyle::new(size).weight(Weight::Bold), None).size.x;
    size * (ui.available_width() / width.max(1.0)).min(1.0)
}

/// An icon on a round plate, and a sum with its name.
fn figure(ui: &mut Ui, icon: Icon, name: &str, sum: &str, color: Color) {
    let r = ui.allocate(vec2(ui.available_width(), 48.0));
    let s = ui.surface;
    let plate = rect(r.min.x, r.min.y + 6.0, 36.0, 36.0);
    ui.painter().fill(plate, Corners::Capsule, color.alpha(0.16));
    ui.painter().icon(plate.center(), 18.0, icon, color.lerp(s.text(), 0.15));
    let (x, small) = (plate.max.x + 10.0, ui.ctx.theme.caption());
    let room = r.max.x - x;
    let mut style = TextStyle::new(ui.ctx.theme.body_size + 3.0).weight(Weight::Semibold);
    let natural = ui.layout_text(sum, &style, None).size.x;
    style.size *= (room / natural.max(1.0)).min(1.0);
    let (name, sum) = (ui.layout_text(name, &small, Some(room)), ui.layout_text(sum, &style, None));
    let y = r.center().y - 0.5 * (name.size.y + sum.size.y);
    ui.painter().text(vec2(x, y), &name, s.secondary());
    ui.painter().text(vec2(x, y + name.size.y), &sum, s.text());
}

fn entry_row(ui: &mut Ui, b: &Book, e: &Entry, picked: bool) -> Option<Act> {
    let (icon, tint, amount) = match e.kind {
        Kind::Expense => (icons::ARROW_UP_RIGHT, ui.ctx.theme.danger, -e.amount),
        Kind::Income => (icons::ARROW_DOWN_LEFT, ui.ctx.theme.success, e.amount),
        Kind::Transfer => (icons::SWAP, ui.surface.secondary(), e.amount),
    };
    let title = b.title(e);
    let account = if e.kind == Kind::Transfer { e.kind.name() } else { b.account(e.account) };
    let detail = if e.note.is_empty() { account.into() } else { format!("{account}  ·  {}", e.note) };
    let plus = if e.kind == Kind::Income { "+" } else { "" };
    let end = format!("{plus}{}", text(amount, b.sign()));
    let r = Row { icon: Some(icon), tint: Some(tint), title: &title, detail: &detail, end: &end, selected: picked, ..Row::default() }.show(ui, e.id);
    let mut act = (r.pressed || r.clicked).then_some(Act::Pick);
    if r.double_clicked {
        act = Some(Act::Edit);
    }
    r.context_menu(ui, |ui| act = change_menu(ui).or(act));
    act
}

fn change_menu(ui: &mut Ui) -> Option<Act> {
    let mut act = None;
    if ui.add(MenuItem::new(tr("Edit…")).icon(icons::PENCIL)).clicked {
        act = Some(Act::Edit);
    }
    if ui.add(MenuItem::new(tr("Remove")).icon(icons::TRASH).destructive()).clicked {
        act = Some(Act::Remove);
    }
    act
}

/// A row for an account or a category. A click edits it.
fn named_row(ui: &mut Ui, row: &Row, id: u32) -> Option<Act> {
    let r = row.show(ui, id);
    let mut act = r.clicked.then_some(Act::Edit);
    if r.focused && ui.ctx.input.take_key(Key::Delete) {
        act = Some(Act::Remove);
    }
    r.context_menu(ui, |ui| act = change_menu(ui).or(act));
    act
}

impl Program for Ledger {
    fn header(&mut self, ui: &mut Ui) {
        if self.kept.is_broken() {
            return;
        }
        self.keys(ui);
        self.typing = false;
        kit::sections_menu(ui, &mut self.page, &PAGES.map(|(icon, name)| (icon, tr(name))));
        ui.row_right(|ui| {
            if !kit::is_narrow(ui) {
                self.export_menu(ui);
            }
            let add = if kit::is_narrow(ui) {
                tool(ui, icons::PLUS, tr("New entry (Ctrl+N)"))
            } else {
                ui.add(Button::new(tr("New entry")).icon(icons::PLUS).prominent()).tooltip(ui, "Ctrl+N").clicked
            };
            if add {
                self.add(ui);
            }
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        if self.kept.show_broken(ui) {
            return;
        }
        self.files(ui);
        let mut all = ui.available();
        if self.kept.trouble().is_some() {
            let head = ui.at(ui.id().with("trouble"), all.shrink(12.0), |ui| self.kept.show_trouble(ui));
            all.min.y = head.rect.max.y;
        }
        ui.at(ui.id().with("pages"), all, |ui| {
            let before = self.page;
            let mut page = before;
            kit::sections(ui, &mut page, &PAGES.map(|(icon, name)| (icon, tr(name))), |ui, page| match page {
                0 => self.overview(ui),
                1 => self.entries(ui),
                2 => self.accounts(ui),
                _ => self.categories(ui),
            });
            // A page may have gone to another one by itself.
            if page != before {
                self.page = page;
            }
        });
        self.dialogs(ui);
    }

    fn system_event(&mut self, _: &mut Context, e: &abi::Event) -> bool {
        if e.kind == ev::FOCUS && self.entry.is_none() && self.name.is_none() {
            self.kept.look_again();
        }
        false
    }

    fn close_requested(&mut self, _: &mut Context) -> bool {
        self.kept.may_close()
    }
}

/// Answers a command in the terminal, and writes the same to the log.
fn tell(s: &str) {
    println!("ledger: {s}");
    log(s);
}

fn command(args: &[String]) -> i32 {
    let kept = keep();
    if kept.is_broken() {
        // The log has more about it.
        println!("ledger: cannot read {FILE}");
        return 1;
    }
    let b = &kept.now;
    match args {
        [a] if a == "--balance" => {
            for a in &b.accounts {
                println!("{}\t{}", a.name, text(b.balance(a), b.sign()));
            }
            log(&format!("{} accounts, {} entries", b.accounts.len(), b.entries.len()));
            0
        }
        [a, file] if a == "--export" => match std::fs::write(file, csv(b, &b.entries)) {
            Ok(()) => {
                tell(&format!("exported {} entries", b.entries.len()));
                0
            }
            Err(e) => {
                tell(&format!("cannot export: {e}"));
                1
            }
        },
        _ => {
            println!("usage: ledger [--balance | --export FILE]");
            2
        }
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let args = rt::args();
    if !args.is_empty() {
        std::process::exit(command(&args));
    }
    App::new("Money Book").size(960.0, 660.0).run_program(Ledger::new());
}
