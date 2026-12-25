//! The accounts, categories and entries, what they add up to, and the file that keeps them.

use alovira::{Date, tr};
use notes::keep::{from_text, to_text};

use crate::money::{CURRENCIES, MOST, Money, plain};

pub const FILE: &str = "/home/.ledger";
/// The first word of the file.
const KIND: &str = "ochre-ledger";
pub const MAX_ENTRIES: usize = 20_000;
/// Most accounts, and most categories.
pub const MAX_NAMES: usize = 100;
pub const MAX_NAME: usize = 40;
pub const MAX_NOTE: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Expense,
    Income,
    /// From one account to another one.
    Transfer,
}

const KINDS: [(Kind, &str); 3] = [(Kind::Expense, "out"), (Kind::Income, "in"), (Kind::Transfer, "move")];

impl Kind {
    fn code(self) -> &'static str {
        KINDS[self as usize].1
    }

    fn of(code: &str) -> Option<Self> {
        KINDS.iter().find(|k| k.1 == code).map(|k| k.0)
    }

    pub fn name(self) -> &'static str {
        tr(["Expense", "Income", "Transfer"][self as usize])
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub id: u32,
    pub name: String,
    /// What was in it before the first entry.
    pub opening: Money,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Category {
    pub id: u32,
    pub name: String,
    pub income: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Tells it apart from the others while the program runs.
    pub id: u64,
    pub date: Date,
    pub kind: Kind,
    /// Always more than zero.
    pub amount: Money,
    pub account: u32,
    /// The category, or the account that a transfer goes to.
    pub other: u32,
    pub note: String,
}

/// A month, by its first day.
pub fn month_of(d: Date) -> Date {
    d.add_days(1 - i64::from(d.day()))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Book {
    /// Index in [`CURRENCIES`].
    pub currency: usize,
    pub accounts: Vec<Account>,
    pub categories: Vec<Category>,
    /// The latest day comes first, and of one day the entry that was added last.
    pub entries: Vec<Entry>,
}

impl Default for Book {
    /// What a new book begins with. The names are the user's from then on.
    fn default() -> Self {
        let accounts = ["Cash", "Bank"];
        let categories = [
            ("Food", false),
            ("Household", false),
            ("Travel", false),
            ("Health", false),
            ("Shopping", false),
            ("Fun", false),
            ("Other expenses", false),
            ("Salary", true),
            ("Other income", true),
        ];
        Self {
            currency: 0,
            accounts: accounts.iter().zip(1..).map(|(n, id)| Account { id, name: tr(n).into(), opening: 0 }).collect(),
            categories: categories.iter().zip(1..).map(|((n, income), id)| Category { id, name: tr(n).into(), income: *income }).collect(),
            entries: Vec::new(),
        }
    }
}

fn parse_date(s: &str) -> Option<Date> {
    let parts: Vec<&str> = s.split('-').collect();
    let [y, m, d] = parts[..] else { return None };
    let digits = [y.len(), m.len(), d.len()] == [4, 2, 2] && parts.concat().bytes().all(|b| b.is_ascii_digit());
    Date::new(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?).filter(|_| digits)
}

pub fn date_text(d: Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day())
}

pub fn clean(s: &str, most: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(most).collect::<String>().trim().into()
}

impl Book {
    fn empty() -> Self {
        Self { currency: 0, accounts: Vec::new(), categories: Vec::new(), entries: Vec::new() }
    }

    pub fn sign(&self) -> &'static str {
        CURRENCIES[self.currency].1
    }

    pub fn account(&self, id: u32) -> &str {
        self.accounts.iter().find(|a| a.id == id).map_or("", |a| &a.name)
    }

    pub fn category(&self, id: u32) -> &str {
        self.categories.iter().find(|c| c.id == id).map_or("", |c| &c.name)
    }

    /// The categories for a kind of entry.
    pub fn categories_of(&self, kind: Kind) -> Vec<&Category> {
        self.categories.iter().filter(|c| c.income == (kind == Kind::Income)).collect()
    }

    /// The name of what an entry is about.
    pub fn title(&self, e: &Entry) -> String {
        match e.kind {
            Kind::Transfer => format!("{} → {}", self.account(e.account), self.account(e.other)),
            _ => self.category(e.other).into(),
        }
    }

    fn is_known(&self, e: &Entry) -> bool {
        let has_account = |id| self.accounts.iter().any(|a| a.id == id);
        let other = match e.kind {
            Kind::Transfer => has_account(e.other) && e.other != e.account,
            _ => self.categories.iter().any(|c| c.id == e.other && c.income == (e.kind == Kind::Income)),
        };
        has_account(e.account) && other && (1..=MOST).contains(&e.amount)
    }

    /// Adds an entry, or puts it in place of the one with its id.
    pub fn put(&mut self, mut e: Entry, old: Option<u64>) {
        e.id = old.unwrap_or_else(|| self.entries.iter().map(|e| e.id + 1).max().unwrap_or(0));
        if let Some(i) = self.entries.iter().position(|o| Some(o.id) == old) {
            if self.entries[i].date == e.date {
                self.entries[i] = e;
                return;
            }
            self.entries.remove(i);
        }
        let at = self.entries.partition_point(|o| o.date > e.date);
        self.entries.insert(at, e);
    }

    pub fn balance(&self, account: &Account) -> Money {
        let part = |e: &Entry| match e.kind {
            Kind::Income if e.account == account.id => e.amount,
            Kind::Expense | Kind::Transfer if e.account == account.id => -e.amount,
            Kind::Transfer if e.other == account.id => e.amount,
            _ => 0,
        };
        account.opening + self.entries.iter().map(part).sum::<Money>()
    }

    pub fn total(&self) -> Money {
        self.accounts.iter().map(|a| self.balance(a)).sum()
    }

    pub fn of_month(&self, month: Date) -> &[Entry] {
        let next = month.add_months(1);
        let from = self.entries.partition_point(|e| e.date >= next);
        let to = self.entries.partition_point(|e| e.date >= month);
        &self.entries[from..to]
    }

    /// What came in and what went out in a month. Transfers are neither.
    pub fn sums(&self, month: Date) -> (Money, Money) {
        let sum = |kind| self.of_month(month).iter().filter(|e| e.kind == kind).map(|e| e.amount).sum();
        (sum(Kind::Income), sum(Kind::Expense))
    }

    /// The categories that money went to in a month, the largest first.
    pub fn spent(&self, month: Date) -> Vec<(&Category, Money)> {
        let of = |id| self.of_month(month).iter().filter(|e| e.kind == Kind::Expense && e.other == id).map(|e| e.amount).sum::<Money>();
        let mut all: Vec<_> = self.categories.iter().map(|c| (c, of(c.id))).filter(|c| c.1 > 0).collect();
        all.sort_by_key(|c| -c.1);
        all
    }

    /// The places of the entries that all words are found in.
    pub fn find(&self, words: &str) -> Vec<usize> {
        let words: Vec<String> = words.to_lowercase().split_whitespace().map(str::to_owned).collect();
        let fits = |e: &Entry| {
            let text = format!("{}\n{}\n{}\n{}\n{}", self.title(e), self.account(e.account), e.note, plain(e.amount), date_text(e.date)).to_lowercase();
            words.iter().all(|w| text.contains(w) || text.contains(&w.replace(',', "")))
        };
        (0..self.entries.len()).filter(|i| fits(&self.entries[*i])).collect()
    }

    pub fn account_is_used(&self, id: u32) -> bool {
        self.entries.iter().any(|e| e.account == id || (e.kind == Kind::Transfer && e.other == id))
    }

    pub fn category_is_used(&self, id: u32) -> bool {
        self.entries.iter().any(|e| e.kind != Kind::Transfer && e.other == id)
    }
}

pub fn write(b: &Book) -> String {
    let mut rows = vec![vec!["currency".into(), CURRENCIES[b.currency].0.into()]];
    rows.extend(b.accounts.iter().map(|a| vec!["account".into(), a.id.to_string(), plain(a.opening), a.name.clone()]));
    rows.extend(b.categories.iter().map(|c| vec!["category".into(), c.id.to_string(), if c.income { "in" } else { "out" }.into(), c.name.clone()]));
    let entry =
        |e: &Entry| vec!["entry".into(), date_text(e.date), e.kind.code().into(), plain(e.amount), e.account.to_string(), e.other.to_string(), e.note.clone()];
    rows.extend(b.entries.iter().map(entry));
    to_text(KIND, rows)
}

/// The book in a text, the first wrong line, and how many entries were read.
pub fn read(text: &str) -> (Book, Option<usize>, usize) {
    let mut b = Book::empty();
    let money = |s: &str| crate::money::parse(s);
    let found = from_text(KIND, text, |f| {
        let f: Vec<&str> = f.iter().map(String::as_str).collect();
        let is_name = |n: &str| !n.is_empty() && clean(n, MAX_NAME) == n;
        match f[..] {
            ["currency", code] => b.currency = CURRENCIES.iter().position(|c| c.0 == code)?,
            ["account", id, opening, name] => {
                let id = id.parse().ok().filter(|id| is_name(name) && b.accounts.len() < MAX_NAMES && b.accounts.iter().all(|a| a.id != *id))?;
                b.accounts.push(Account { id, name: name.into(), opening: money(opening)? });
            }
            ["category", id, kind, name] => {
                let id = id.parse().ok().filter(|id| is_name(name) && b.categories.len() < MAX_NAMES && b.categories.iter().all(|c| c.id != *id))?;
                let income = Kind::of(kind).filter(|k| *k != Kind::Transfer)? == Kind::Income;
                b.categories.push(Category { id, name: name.into(), income });
            }
            ["entry", date, kind, amount, account, other, note] => {
                let (account, other) = (account.parse().ok()?, other.parse().ok()?);
                let id = b.entries.len() as u64;
                let e = Entry { id, date: parse_date(date)?, kind: Kind::of(kind)?, amount: money(amount)?, account, other, note: note.into() };
                (b.is_known(&e) && b.entries.len() < MAX_ENTRIES && clean(note, MAX_NOTE) == note).then_some(())?;
                b.entries.push(e);
            }
            _ => return None,
        }
        Some(())
    });
    // Every id is the place in the file, where the newest one comes first.
    let count = b.entries.len();
    b.entries.sort_by_key(|e| std::cmp::Reverse(e.date));
    // Without these nothing could be written down.
    if b.accounts.is_empty() {
        b.accounts = Book::default().accounts;
    }
    for income in [false, true] {
        if !b.categories.iter().any(|c| c.income == income) {
            let next = b.categories.iter().map(|c| c.id + 1).max().unwrap_or(1);
            b.categories.push(Category { id: next, name: tr(if income { "Other income" } else { "Other expenses" }).into(), income });
        }
    }
    (b, found.bad, count)
}

/// A table for spreadsheets, of these entries. Money that went out is less than zero.
pub fn csv<'a>(b: &Book, entries: impl IntoIterator<Item = &'a Entry>) -> String {
    let cell = |s: &str| if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.into() };
    let line = |cells: [&str; 8]| cells.map(cell).join(",") + "\r\n";
    // The first sign tells spreadsheets that the letters are UTF-8.
    let head = ["Date", "Kind", "Category", "Account", "To account", "Amount", "Currency", "Note"].map(tr);
    let mut out = format!("\u{feff}{}", line(head));
    for e in entries {
        let (category, to) = if e.kind == Kind::Transfer { ("", b.account(e.other)) } else { (b.category(e.other), "") };
        let amount = plain(if e.kind == Kind::Expense { -e.amount } else { e.amount });
        out += &line([&date_text(e.date), e.kind.name(), category, b.account(e.account), to, &amount, CURRENCIES[b.currency].0, &e.note]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(s: &str) -> Date {
        parse_date(s).unwrap()
    }

    fn some() -> Book {
        let mut b = Book::default();
        b.accounts[0].opening = 10_000;
        let mut add =
            |date, kind, amount, account, other, note: &str| b.put(Entry { id: 0, date: day(date), kind, amount, account, other, note: note.into() }, None);
        add("2026-12-05", Kind::Expense, 5_025, 1, 1, "lunch, \"big\"");
        add("2026-11-30", Kind::Income, 3_000_000, 2, 8, "");
        add("2026-12-31", Kind::Expense, 10, 2, 2, "ค่าน้ำ");
        add("2026-12-05", Kind::Transfer, 100_000, 2, 1, "");
        add("2027-01-01", Kind::Expense, 1, 1, 1, "");
        b
    }

    #[test]
    fn sums_are_exact() {
        let b = some();
        assert_eq!((b.balance(&b.accounts[0]), b.balance(&b.accounts[1])), (10_000 - 5_025 + 100_000 - 1, 3_000_000 - 10 - 100_000));
        assert_eq!(b.total(), 10_000 + 3_000_000 - 5_025 - 10 - 1);
        assert_eq!(b.sums(day("2026-12-01")), (0, 5_035));
        assert_eq!(b.sums(day("2026-11-01")), (3_000_000, 0));
        assert_eq!(b.of_month(day("2026-12-01")).len(), 3);
        assert_eq!(b.spent(day("2026-12-01")).iter().map(|c| (c.0.id, c.1)).collect::<Vec<_>>(), [(1, 5_025), (2, 10)]);
        assert_eq!(month_of(day("2028-02-29")), day("2028-02-01"));
    }

    #[test]
    fn entries_are_in_order() {
        let mut b = some();
        let dates = |b: &Book| b.entries.iter().map(|e| (date_text(e.date), e.kind)).collect::<Vec<_>>();
        assert_eq!(dates(&b)[2], ("2026-12-05".into(), Kind::Transfer), "the later one of a day comes first");
        let old = b.entries[0].clone();
        b.put(Entry { date: day("2026-01-01"), ..old.clone() }, Some(old.id));
        assert_eq!((b.entries.len(), dates(&b)[4].0.as_str(), b.entries[4].id), (5, "2026-01-01", old.id));
        assert_eq!(b.find("LUNCH").len(), 1);
        assert_eq!((b.find("50.25").len(), b.find("30,000").len(), b.find("ค่าน้ำ").len(), b.find("2026-12").len()), (1, 1, 1, 3));
    }

    #[test]
    fn the_book_comes_back_from_the_file() {
        let b = some();
        let text = write(&b);
        let (back, bad, count) = read(&text);
        assert_eq!((write(&back), bad, count), (text, None, 5));
        assert_eq!(write(&read(&write(&Book::default())).0), write(&Book::default()));
    }

    #[test]
    fn wrong_lines_are_damage() {
        let text = write(&some());
        for (from, to) in [
            ("THB", "XXX"),
            ("\t50.25\t", "\t-50.25\t"),
            ("\t50.25\t", "\t0.00\t"),
            ("\t50.25\t", "\t50.255\t"),
            ("move\t1000.00\t2\t1", "move\t1000.00\t2\t2"),
            ("out\t50.25\t1\t1", "out\t50.25\t9\t1"),
            ("out\t50.25\t1\t1", "in\t50.25\t1\t1"),
            ("2026-12-31", "2026-12-32"),
            ("account\t2", "account\t1"),
        ] {
            let wrong = text.replacen(from, to, 1);
            assert!(wrong != text && read(&wrong).1.is_some(), "{from:?} {to:?}");
        }
        // Even of nothing one can go on.
        let (b, bad, count) = read("");
        assert!(bad.is_some() && count == 0 && !b.accounts.is_empty() && b.categories.len() == 2);
    }

    #[test]
    fn tables_are_quoted() {
        let b = some();
        let text = csv(&b, &b.entries);
        assert_eq!(text.lines().count(), 6);
        assert!(text.starts_with('\u{feff}') && text.contains("\"lunch, \"\"big\"\"\"\r\n") && text.contains(",-50.25,THB,"));
    }

    #[test]
    fn what_is_used_is_known() {
        let b = some();
        assert!(b.account_is_used(1) && b.category_is_used(8) && !b.category_is_used(9));
    }
}
