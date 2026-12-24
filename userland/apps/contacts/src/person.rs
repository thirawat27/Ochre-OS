//! The people, and the file that keeps them.

use alovira::Date;
use notes::keep::{Read, from_text, to_text};

pub const FILE: &str = "/home/.contacts";
/// The first word of the file.
const KIND: &str = "ochre-contacts";
/// Most people kept, and the longest field in characters.
pub const MAX_PEOPLE: usize = 5000;
pub const MAX_TEXT: usize = 200;
/// Longest address and note, and most numbers or mail addresses of a person.
pub const MAX_LONG: usize = 2000;
pub const MAX_LINES: usize = 10;

/// A birthday, of which the year may be unknown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Birthday {
    pub year: Option<i32>,
    pub month: u8,
    pub day: u8,
}

impl Birthday {
    pub fn new(year: Option<i32>, month: u8, day: u8) -> Option<Self> {
        // A year with a 29 February stands in for an unknown one.
        Date::new(year.unwrap_or(2000), month, day)?;
        year.is_none_or(|y| (1800..=2200).contains(&y)).then_some(Self { year, month, day })
    }

    /// "1990-05-17", or "--05-17" without the year. Dashes may be left out, and a time may follow.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().split('T').next()?;
        let (year, rest) = match s.strip_prefix("--") {
            Some(rest) => (None, rest),
            None => (Some(s.get(..4)?), s.get(4..)?),
        };
        let digits: String = rest.chars().filter(|c| *c != '-').collect();
        if digits.len() != 4 || !digits.bytes().chain(year.unwrap_or("").bytes()).all(|b| b.is_ascii_digit()) {
            return None;
        }
        let year = year.map(str::parse).transpose().ok()?;
        Self::new(year, digits[..2].parse().ok()?, digits[2..].parse().ok()?)
    }

    pub fn text(self) -> String {
        let year = self.year.map_or("-".into(), |y| format!("{y:04}"));
        format!("{year}-{:02}-{:02}", self.month, self.day)
    }

    /// The next time it is celebrated, today included. One on 29 February is on the 28th in other
    /// years.
    pub fn next(self, today: Date) -> Date {
        let in_year = |y| Date::new(y, self.month, self.day).or(Date::new(y, 2, 28)).unwrap_or(today);
        let this = in_year(today.year());
        if this >= today { this } else { in_year(today.year() + 1) }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Person {
    /// Tells it apart from the others while the program runs.
    pub id: u64,
    pub name: String,
    pub company: String,
    pub phones: Vec<String>,
    pub mails: Vec<String>,
    pub address: String,
    pub birthday: Option<Birthday>,
    pub note: String,
}

fn line(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(MAX_TEXT).collect::<String>().trim().into()
}

fn long(s: &str) -> String {
    s.replace("\r\n", "\n").chars().filter(|c| !c.is_control() || *c == '\n').take(MAX_LONG).collect::<String>().trim().into()
}

impl Person {
    /// Without what does not belong into the fields, and without empty ones.
    pub fn cleaned(self) -> Self {
        let lines = |all: Vec<String>| -> Vec<String> { all.iter().map(|s| line(s)).filter(|s| !s.is_empty()).take(MAX_LINES).collect() };
        Self {
            id: self.id,
            name: line(&self.name),
            company: line(&self.company),
            phones: lines(self.phones),
            mails: lines(self.mails),
            address: long(&self.address),
            birthday: self.birthday,
            note: long(&self.note),
        }
    }

    /// What the person is called in the list: the name, or else what there is.
    pub fn title(&self) -> &str {
        let all = [&self.name, &self.company].into_iter().chain(&self.phones).chain(&self.mails);
        all.map(String::as_str).find(|s| !s.is_empty()).unwrap_or("")
    }

    /// Whether both are the same person with the same data.
    pub fn is_same(&self, other: &Self) -> bool {
        Self { id: other.id, ..self.clone() } == *other
    }

    /// Whether all of the words are found. A number is found without its spaces and dashes.
    pub fn fits(&self, words: &str) -> bool {
        let text = [&self.name, &self.company, &self.address, &self.note].into_iter().chain(&self.phones).chain(&self.mails);
        let text = text.map(|s| s.to_lowercase()).collect::<Vec<_>>().join("\n");
        let digits = |s: &str| s.chars().filter(char::is_ascii_digit).collect::<String>();
        let number = digits(words);
        let is_number = number.len() > 2 && words.chars().all(|c| c.is_ascii_digit() || " -+().".contains(c));
        (is_number && self.phones.iter().any(|p| digits(p).contains(&number))) || words.to_lowercase().split_whitespace().all(|w| text.contains(w))
    }
}

/// Puts people in the order of their names. Thai vowels that are written before their consonant
/// count after it, as in a dictionary.
pub fn sort(all: &mut [Person]) {
    all.sort_by_cached_key(|p| {
        let mut letters: Vec<char> = p.title().to_lowercase().chars().collect();
        let mut i = 0;
        while i + 1 < letters.len() {
            if ('\u{0e40}'..='\u{0e44}').contains(&letters[i]) {
                letters.swap(i, i + 1);
                i += 1;
            }
            i += 1;
        }
        letters
    });
}

pub fn write(all: &[Person]) -> String {
    let row = |p: &Person| {
        let birthday = p.birthday.map_or(String::new(), Birthday::text);
        vec![p.name.clone(), p.company.clone(), p.phones.join("\n"), p.mails.join("\n"), p.address.clone(), birthday, p.note.clone()]
    };
    to_text(KIND, all.iter().map(row))
}

pub fn read(text: &str) -> Read<Person> {
    let mut id = 0;
    from_text(KIND, text, |f| {
        let [name, company, phones, mails, address, birthday, note] = f else { return None };
        id += 1;
        let birthday = if birthday.is_empty() { None } else { Some(Birthday::parse(birthday)?) };
        let lines = |s: &str| s.lines().map(str::to_owned).collect();
        let (phones, mails) = (lines(phones), lines(mails));
        let p = Person { id, name: name.clone(), company: company.clone(), phones, mails, address: address.clone(), birthday, note: note.clone() };
        // What this program would not have written is damage.
        (id <= MAX_PEOPLE as u64 && !p.title().is_empty() && p.clone().cleaned() == p).then_some(p)
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn somebody() -> Person {
        Person {
            id: 1,
            name: "Malee Suksan".into(),
            company: "Ochre Café".into(),
            phones: vec!["081-234 5678".into(), "+66 2 123 4567".into()],
            mails: vec!["malee@example.org".into()],
            address: "1/2 Moo 3\nChiang Mai 50000".into(),
            birthday: Birthday::new(Some(1990), 5, 17),
            note: "ชอบ; กาแฟ, \\ ดำ".into(),
        }
    }

    #[test]
    fn people_come_back_from_the_file() {
        let all = vec![somebody(), Person { id: 2, phones: vec!["191".into()], birthday: Birthday::new(None, 2, 29), ..Person::default() }];
        assert_eq!(read(&write(&all)), Read { items: all.clone(), bad: None });
        let wrong = write(&all).replace("1990-05-17", "1990-05-32");
        assert_eq!((read(&wrong).items.len(), read(&wrong).bad), (1, Some(2)));
        assert_eq!(read("ochre-contacts 1\n\t\t\t\t\t\t\nend 1\n").bad, Some(2), "nobody");
    }

    #[test]
    fn birthdays_are_real_days() {
        let text = |s| Birthday::parse(s).map(Birthday::text);
        assert_eq!(text("19900517").as_deref(), Some("1990-05-17"));
        assert_eq!(text("1990-05-17T00:00:00Z").as_deref(), Some("1990-05-17"));
        assert_eq!((text("--0229").as_deref(), text("--02-29").as_deref()), (Some("--02-29"), Some("--02-29")));
        for bad in ["", "1990", "1991-02-29", "1990-13-01", "+990-01-01", "๑๙๙๐-01-01", "0000-01-01", "17/5/1990"] {
            assert_eq!(text(bad), None, "{bad}");
        }
        let day = |y, m, d| Date::new(y, m, d).unwrap();
        let leap = Birthday::new(None, 2, 29).unwrap();
        assert_eq!(leap.next(day(2027, 1, 1)), day(2027, 2, 28));
        assert_eq!(leap.next(day(2027, 3, 1)), day(2028, 2, 29));
        assert_eq!(leap.next(day(2028, 2, 29)), day(2028, 2, 29));
    }

    #[test]
    fn people_are_found() {
        let p = somebody();
        for words in ["", "malee", "SUK mal", "0812345", "081 234-5", "กาแฟ", "example.org", "chiang"] {
            assert!(p.fits(words), "{words}");
        }
        assert!(!p.fits("somchai") && !p.fits("0899"));
    }

    #[test]
    fn names_are_in_order() {
        let mut all: Vec<Person> = ["แดง", "bob", "ดำ", "Alice", "เกด", "ขวัญ"].map(|n| Person { name: n.into(), ..Person::default() }).into();
        sort(&mut all);
        assert_eq!(all.iter().map(Person::title).collect::<Vec<_>>(), ["Alice", "bob", "เกด", "ขวัญ", "ดำ", "แดง"]);
    }

    #[test]
    fn fields_are_cleaned() {
        let p = Person { name: " a\tb\n".into(), phones: vec![" ".into(), "1".into()], address: "x\r\ny\u{7}\n".into(), ..Person::default() }.cleaned();
        assert_eq!((p.name.as_str(), p.phones.len(), p.address.as_str()), ("ab", 1, "x\ny"));
        assert_eq!(Person { name: "ก".repeat(500), ..Person::default() }.cleaned().name.chars().count(), MAX_TEXT);
    }
}
