//! What the vault holds, and new passwords.

use notes::keep::{from_text, to_text};
use zeroize::Zeroizing;

/// The first word of the text that is locked.
const KIND: &str = "ochre-vault";
pub const MAX_ITEMS: usize = 5000;
/// Longest field and longest note, in characters.
pub const MAX_TEXT: usize = 200;
pub const MAX_NOTE: usize = 5000;

/// Secret text, whose memory is cleared when it goes away.
pub type Secret = Zeroizing<String>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    /// Tells it apart from the others while the program runs.
    pub id: u64,
    pub title: String,
    pub user: String,
    pub password: Secret,
    pub site: String,
    pub note: Secret,
    /// Since when it has this password: seconds since 1970, in the time of the place.
    pub since: u64,
}

impl Item {
    /// Whether all words are found. The password and the note are not searched, so that nothing
    /// about them shows.
    pub fn fits(&self, words: &str) -> bool {
        let text = format!("{}\n{}\n{}", self.title, self.user, self.site).to_lowercase();
        words.to_lowercase().split_whitespace().all(|w| text.contains(w))
    }

    pub fn fields(&self) -> Vec<String> {
        vec![self.title.clone(), self.user.clone(), self.password.to_string(), self.site.clone(), self.note.to_string(), self.since.to_string()]
    }

    pub fn of(f: &[String], id: u64) -> Option<Self> {
        let [title, user, password, site, note, since] = f else { return None };
        let secret = |s: &String| Zeroizing::new(s.clone());
        Some(Self {
            id,
            title: title.clone(),
            user: user.clone(),
            password: secret(password),
            site: site.clone(),
            note: secret(note),
            since: since.parse().ok()?,
        })
    }
}

/// By title, then by user.
pub fn sort(items: &mut [Item]) {
    items.sort_by_cached_key(|i| (i.title.to_lowercase(), i.user.to_lowercase(), i.id));
}

pub fn write(items: &[Item]) -> Secret {
    Zeroizing::new(to_text(KIND, items.iter().map(Item::fields)))
}

/// The items of a text, if all of it is as it should be.
pub fn read(text: &[u8]) -> Option<Vec<Item>> {
    let mut id = 0;
    let found = from_text(KIND, std::str::from_utf8(text).ok()?, |f| {
        id += 1;
        Item::of(f, id)
    });
    found.bad.is_none().then_some(found.items)
}

/// What new passwords are made of.
#[derive(Clone, Copy, Debug)]
pub struct Mix {
    pub length: usize,
    pub digits: bool,
    pub symbols: bool,
}

impl Default for Mix {
    fn default() -> Self {
        Self { length: 20, digits: true, symbols: true }
    }
}

/// Without letters and digits that are easy to mix up (0 O 1 l I).
const LETTERS: &str = "abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ";
const DIGITS: &str = "23456789";
const SYMBOLS: &str = "!#$%&*+-=?@^_~";

/// Random numbers from the bytes of the system, which it asks for in blocks.
struct Random {
    block: Zeroizing<[u8; 64]>,
    left: usize,
}

impl Random {
    fn new() -> Self {
        Self { block: Zeroizing::new([0; 64]), left: 0 }
    }

    /// A number below `n` (at most 256), each as likely as the others.
    fn below(&mut self, n: usize) -> usize {
        let most = 256 - 256 % n;
        loop {
            if self.left == 0 {
                rt::random_fill(&mut *self.block);
                self.left = self.block.len();
            }
            self.left -= 1;
            let b = usize::from(self.block[self.left]);
            if b < most {
                return b % n;
            }
        }
    }
}

/// A random password that has something of everything that was asked for.
pub fn make(mix: Mix) -> Secret {
    let sets: Vec<&[u8]> = [(true, LETTERS), (mix.digits, DIGITS), (mix.symbols, SYMBOLS)].into_iter().filter(|s| s.0).map(|s| s.1.as_bytes()).collect();
    let all = sets.concat();
    let mut random = Random::new();
    loop {
        let p: Secret = Zeroizing::new((0..mix.length.clamp(8, 64)).map(|_| char::from(all[random.below(all.len())])).collect());
        // Trying again keeps every fitting password as likely as the others.
        if sets.iter().all(|s| p.bytes().any(|b| s.contains(&b))) {
            return p;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some() -> Item {
        let secret = |s: &str| Zeroizing::new(s.to_owned());
        Item {
            id: 1,
            title: "Mail".into(),
            user: "malee".into(),
            password: secret("p\\w\t1"),
            site: "example.org".into(),
            note: secret("สอง\nบรรทัด"),
            since: 5,
        }
    }

    #[test]
    fn items_come_back() {
        let text = write(&[some()]);
        assert_eq!(read(text.as_bytes()), Some(vec![some()]));
        assert_eq!(read(write(&[]).as_bytes()), Some(vec![]));
        assert!(read(&text.as_bytes()[..text.len() - 2]).is_none() && read(b"\xff").is_none());
    }

    #[test]
    fn passwords_are_not_searched() {
        assert!(some().fits("MAIL exam") && some().fits("") && !some().fits("p\\w") && !some().fits("สอง"));
    }

    #[test]
    fn new_passwords_have_what_was_asked_for() {
        for _ in 0..200 {
            let p = make(Mix { length: 8, digits: true, symbols: true });
            let has = |s: &str| p.chars().any(|c| s.contains(c));
            assert!(p.len() == 8 && has(LETTERS) && has(DIGITS) && has(SYMBOLS));
            let p = make(Mix { length: 500, digits: false, symbols: false });
            assert!(p.len() == 64 && p.chars().all(|c| LETTERS.contains(c)));
        }
        let (mut seen, mut random) = ([false; 71], Random::new());
        (0..5000).for_each(|_| seen[random.below(71)] = true);
        assert!(seen.iter().all(|s| *s));
    }
}
