//! The events, and the file that keeps them: one line each with the date, the time or nothing, and
//! the text, with tabs between them.

use alovira::{Date, tr};

pub const FILE: &str = "/home/.calendar";
pub const MAX_TEXT: usize = 200;
const MAX_EVENTS: usize = 5000;

/// "YYYY-MM-DD", a real date between 1900 and 2200.
pub fn parse_date(s: &str) -> Option<Date> {
    let parts: Vec<&str> = s.trim().split('-').collect();
    let [y, m, d] = parts[..] else { return None };
    if [y.len(), m.len(), d.len()] != [4, 2, 2] || !parts.concat().bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Date::new(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?).filter(|d| (1900..=2200).contains(&d.year()))
}

pub fn date_text(d: Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day())
}

/// "HH:MM", with both digits so that times sort as text.
pub fn parse_time(s: &str) -> Option<&str> {
    let (h, m) = s.split_once(':')?;
    let digits = |t: &str, end: u8| t.len() == 2 && t.bytes().all(|b| b.is_ascii_digit()) && t.parse::<u8>().is_ok_and(|n| n < end);
    (digits(h, 24) && digits(m, 60)).then_some(s)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub date: Date,
    pub time: String,
    pub text: String,
}

impl Item {
    /// A new event, or the reason why it is refused.
    pub fn new(date: Date, time: &str, text: &str) -> Result<Self, String> {
        let text: String = text.chars().filter(|c| !c.is_control()).collect::<String>().trim().into();
        if text.is_empty() {
            return Err(tr("The event needs a description.").into());
        }
        if text.chars().count() > MAX_TEXT {
            return Err(format!("{} {MAX_TEXT} {}", tr("At most"), tr("characters.")));
        }
        // "9:30" is as good as "09:30".
        let time = time.trim();
        let time = if time.find(':') == Some(1) { format!("0{time}") } else { time.into() };
        if !time.is_empty() && parse_time(&time).is_none() {
            return Err(tr("The time must be HH:MM (00:00 to 23:59) or empty.").into());
        }
        Ok(Self { date, time, text })
    }
}

/// All events, in order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Events(pub Vec<Item>);

impl Events {
    pub fn parse(text: &str) -> Self {
        let line = |l: &str| {
            let mut f = l.splitn(3, '\t');
            let (date, time, text) = (parse_date(f.next()?)?, f.next()?, f.next()?);
            (time.is_empty() || parse_time(time).is_some()).then(|| Item { date, time: time.into(), text: text.into() })
        };
        let mut all = Self(text.lines().filter_map(line).take(MAX_EVENTS).collect());
        all.sort();
        all
    }

    pub fn write(&self) -> String {
        self.0.iter().map(|i| format!("{}\t{}\t{}\n", date_text(i.date), i.time, i.text)).collect()
    }

    pub fn load() -> Self {
        std::fs::read(FILE).map(|b| Self::parse(&String::from_utf8_lossy(&b))).unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        std::fs::write(FILE, self.write()).map_err(|e| e.to_string())
    }

    fn sort(&mut self) {
        self.0.sort_by(|a, b| (a.date, &a.time).cmp(&(b.date, &b.time)));
    }

    pub fn add(&mut self, item: Item) -> Result<(), String> {
        if self.0.len() >= MAX_EVENTS {
            return Err(tr("Too many events.").into());
        }
        self.0.push(item);
        self.sort();
        Ok(())
    }

    /// The places of the events of a day.
    pub fn of(&self, day: Date) -> std::ops::Range<usize> {
        self.0.partition_point(|i| i.date < day)..self.0.partition_point(|i| i.date <= day)
    }

    pub fn find(&self, words: &str) -> Vec<usize> {
        let words = words.trim().to_lowercase();
        (0..self.0.len()).filter(|i| self.0[*i].text.to_lowercase().contains(&words)).collect()
    }
}

/// The Monday at or before a day.
pub fn monday(d: Date) -> Date {
    d.add_days(-i64::from(d.weekday()))
}

/// The first day that a month shows, and how many weeks it needs.
pub fn weeks(d: Date) -> (Date, usize) {
    let first = d.add_days(1 - i64::from(d.day()));
    let start = monday(first);
    let days = first.add_months(1).days() - start.days();
    (start, (days as usize).div_ceil(7))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(s: &str) -> Date {
        parse_date(s).unwrap()
    }

    #[test]
    fn dates_have_to_be_real() {
        for bad in ["2026-02-30", "2026-13-01", "1899-12-31", "2201-01-01", "2026-1-1", "+026-01-01", "2026-01-01-1", "", "๒๕๖๙-01-01"] {
            assert_eq!(parse_date(bad), None, "{bad}");
        }
        assert_eq!(date_text(day("2028-02-29")), "2028-02-29");
        assert_eq!((parse_time("23:59"), parse_time("24:00"), parse_time("7:00"), parse_time("+1:00")), (Some("23:59"), None, None, None));
    }

    #[test]
    fn the_file_stays_as_it_was() {
        let text = "2026-12-25\t\tHoliday\n2026-12-25\t10:00\tParty\twith tabs\n2027-01-01\t\tปีใหม่\n";
        assert_eq!(Events::parse(text).write(), text);
        let mixed = format!("nonsense\n2026-01-01\t99:00\tx\n2030-01-01\t\tlast\n{text}");
        let all = Events::parse(&mixed);
        assert_eq!(all.0.len(), 4);
        assert_eq!((all.of(day("2026-12-25")), all.of(day("2026-12-26"))), (0..2, 2..2));
        assert_eq!((all.find("PARTY"), all.find("ใหม่")), (vec![1], vec![2]));
    }

    #[test]
    fn events_are_checked() {
        let d = day("2026-12-25");
        assert_eq!(Item::new(d, "9:30", " a\tb\n ").unwrap(), Item { date: d, time: "09:30".into(), text: "ab".into() });
        assert!(Item::new(d, "", " \n").is_err() && Item::new(d, "25:00", "x").is_err() && Item::new(d, "", &"x".repeat(201)).is_err());
    }

    #[test]
    fn weeks_begin_on_monday() {
        // The first of February 2027 is a Monday, and the month has 28 days.
        assert_eq!(weeks(day("2027-02-14")), (day("2027-02-01"), 4));
        assert_eq!(weeks(day("2026-11-01")), (day("2026-10-26"), 6));
        assert_eq!(monday(day("2026-12-27")), day("2026-12-21"));
    }
}
