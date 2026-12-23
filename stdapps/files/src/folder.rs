//! What is in a folder, the order it is shown in, and which of it is chosen.

use std::cmp::Ordering;
use std::collections::HashSet;

use alovira::Sort;
use rt::fs;

use crate::names::{compare, kind, name_of};
use crate::trash::{self, Trash};

/// The columns of the list, as [`Sort::column`] counts them.
pub const NAME: usize = 0;
pub const TIME: usize = 1;
pub const SIZE: usize = 2;
pub const KIND: usize = 3;

/// A file or folder that is shown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    /// Changed, or thrown away, in seconds since 1970.
    pub time: u64,
    /// Something else to say about it, such as where it was found.
    pub note: String,
    /// Its name in the trash.
    pub trashed: Option<String>,
}

impl Entry {
    pub fn is_hidden(&self) -> bool {
        self.name.starts_with('.')
    }
}

/// Reads a folder. The trash looks like one, with the names that things had.
pub fn read(path: &str) -> Result<Vec<Entry>, isize> {
    if path == trash::FOLDER {
        let one = |i: trash::Item| {
            let s = fs::lstat(&i.path).unwrap_or_default();
            let note = crate::names::parent(&i.from).to_owned();
            Entry { name: name_of(&i.from).into(), path: i.path, is_dir: s.is_dir != 0, size: s.size, time: i.time, note, trashed: Some(i.id) }
        };
        return Ok(Trash::default().list().into_iter().map(one).collect());
    }
    let all = fs::read_dir(path)?;
    let one = |d: &abi::DirEntry| Entry {
        name: d.name().into(),
        path: fs::join(path, d.name()),
        is_dir: d.is_dir != 0,
        size: d.size,
        time: d.mtime,
        ..Entry::default()
    };
    Ok(all.iter().filter(|d| !matches!(d.name(), "." | "..")).map(one).collect())
}

/// Puts entries in order. Folders come first.
pub fn sort(all: &mut [Entry], by: Sort) {
    all.sort_by(|a, b| {
        let own = match by.column {
            TIME => a.time.cmp(&b.time),
            // The size of a folder is not known.
            SIZE if !a.is_dir && !b.is_dir => a.size.cmp(&b.size),
            KIND => kind(&a.name, a.is_dir).cmp(&kind(&b.name, b.is_dir)),
            _ => Ordering::Equal,
        };
        let names = compare(&a.name, &b.name);
        let turned = match (own, by.descending) {
            (Ordering::Equal, d) if by.column == NAME => {
                if d {
                    names.reverse()
                } else {
                    names
                }
            }
            (Ordering::Equal, _) => names,
            (o, true) => o.reverse(),
            (o, false) => o,
        };
        b.is_dir.cmp(&a.is_dir).then(turned).then_with(|| a.path.cmp(&b.path))
    });
}

/// What is chosen, by path, so that it stays when the folder is read again.
#[derive(Clone, Debug, Default)]
pub struct Choice {
    pub marked: HashSet<String>,
    /// The entry that the arrow keys go on from, and the one where a range began.
    pub at: Option<usize>,
    from: Option<usize>,
}

impl Choice {
    pub fn has(&self, e: &Entry) -> bool {
        self.marked.contains(&e.path)
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Chooses only one.
    pub fn only(&mut self, all: &[Entry], i: usize) {
        let Some(e) = all.get(i) else { return };
        self.marked = HashSet::from([e.path.clone()]);
        (self.at, self.from) = (Some(i), Some(i));
    }

    /// Goes to an entry with the pointer or the keys. `adds` keeps the others, and `extends` takes
    /// everything on the way from where the range began.
    pub fn go(&mut self, all: &[Entry], i: usize, adds: bool, extends: bool) {
        let Some(e) = all.get(i) else { return };
        if extends {
            let from = self.from.or(self.at).unwrap_or(i).min(all.len() - 1);
            if !adds {
                self.marked.clear();
            }
            self.marked.extend(all[from.min(i)..=from.max(i)].iter().map(|e| e.path.clone()));
            (self.at, self.from) = (Some(i), Some(from));
        } else if adds {
            if !self.marked.remove(&e.path) {
                self.marked.insert(e.path.clone());
            }
            (self.at, self.from) = (Some(i), Some(i));
        } else {
            self.only(all, i);
        }
    }

    pub fn everything(&mut self, all: &[Entry]) {
        self.marked = all.iter().map(|e| e.path.clone()).collect();
    }

    pub fn invert(&mut self, all: &[Entry]) {
        self.marked = all.iter().filter(|e| !self.has(e)).map(|e| e.path.clone()).collect();
    }

    /// Chooses these paths, and forgets those that are gone.
    pub fn set(&mut self, all: &[Entry], paths: impl IntoIterator<Item = String>) {
        let wanted: HashSet<String> = paths.into_iter().collect();
        self.marked = all.iter().filter(|e| wanted.contains(&e.path)).map(|e| e.path.clone()).collect();
        self.at = all.iter().position(|e| self.has(e));
        self.from = self.at;
    }

    /// The entries were read again: what is gone cannot be chosen.
    pub fn keep(&mut self, all: &[Entry], before: &[Entry]) {
        let at = self.at.and_then(|i| before.get(i)).map(|e| &e.path);
        let new = at.and_then(|p| all.iter().position(|e| e.path == *p)).or(self.at.filter(|_| !all.is_empty()).map(|i| i.min(all.len().max(1) - 1)));
        let there: HashSet<&str> = all.iter().map(|e| e.path.as_str()).collect();
        self.marked.retain(|p| there.contains(p.as_str()));
        (self.at, self.from) = (new, new);
    }

    /// Those that are chosen, in the order they are shown.
    pub fn of<'a>(&self, all: &'a [Entry]) -> Vec<&'a Entry> {
        all.iter().filter(|e| self.has(e)).collect()
    }
}

/// The next entry whose name begins with what was typed, after the one at `at`. While the same
/// letter is typed again and again, it goes through all of them.
pub fn by_letters(all: &[Entry], typed: &str, at: Option<usize>) -> Option<usize> {
    let typed = typed.to_lowercase();
    let first = typed.chars().next()?;
    let same = typed.chars().all(|c| c == first);
    let (wanted, from) = if same { (first.to_string(), at.map_or(0, |i| i + 1)) } else { (typed, at.unwrap_or(0)) };
    let n = all.len();
    (0..n).map(|k| (from + k) % n).find(|i| all[*i].name.to_lowercase().starts_with(&wanted))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some(names: &[&str]) -> Vec<Entry> {
        let one = |(i, n): (usize, &&str)| Entry {
            name: n.trim_end_matches('/').into(),
            path: format!("/{n}"),
            is_dir: n.ends_with('/'),
            size: 100 - i as u64,
            time: i as u64,
            ..Entry::default()
        };
        names.iter().enumerate().map(one).collect()
    }

    fn order(column: usize, descending: bool) -> Vec<String> {
        let mut all = some(&["b.txt", "a10.png", "z/", "a2.png", "c/"]);
        sort(&mut all, Sort { column, descending });
        all.into_iter().map(|e| e.name).collect()
    }

    #[test]
    fn folders_are_always_first() {
        assert_eq!(order(NAME, false), ["c", "z", "a2.png", "a10.png", "b.txt"]);
        assert_eq!(order(NAME, true), ["z", "c", "b.txt", "a10.png", "a2.png"]);
        assert_eq!(order(SIZE, false), ["c", "z", "a2.png", "a10.png", "b.txt"], "folders by name");
        assert_eq!(order(TIME, true), ["c", "z", "a2.png", "a10.png", "b.txt"]);
        assert_eq!(order(KIND, false), ["c", "z", "a2.png", "a10.png", "b.txt"], "the same kind by name");
    }

    fn marked(c: &Choice, all: &[Entry]) -> String {
        c.of(all).iter().map(|e| e.name.as_str()).collect()
    }

    #[test]
    fn ranges_and_single_ones() {
        let all = some(&["a", "b", "c", "d", "e"]);
        let mut c = Choice::default();
        c.go(&all, 1, false, false);
        c.go(&all, 3, false, true);
        assert_eq!(marked(&c, &all), "bcd");
        c.go(&all, 0, false, true);
        assert_eq!(marked(&c, &all), "ab", "from the same start");
        c.go(&all, 4, true, false);
        c.go(&all, 0, true, false);
        assert_eq!(marked(&c, &all), "be");
        c.go(&all, 2, true, true);
        assert_eq!(marked(&c, &all), "abce");
        c.invert(&all);
        assert_eq!(marked(&c, &all), "d");
        c.go(&all, 99, false, false);
        c.go(&[], 0, false, true);
        assert_eq!(marked(&c, &all), "d");
        c.everything(&all);
        assert_eq!(marked(&c, &all), "abcde");
    }

    #[test]
    fn the_choice_survives_a_new_look() {
        let all = some(&["a", "b", "c", "d"]);
        let mut c = Choice::default();
        c.go(&all, 1, false, false);
        c.go(&all, 2, false, true);
        let new = some(&["0", "a", "c", "d"]);
        c.keep(&new, &all);
        assert_eq!((marked(&c, &new), c.at), ("c".into(), Some(2)));
        c.keep(&[], &new);
        assert_eq!((c.marked.len(), c.at), (0, None));
        c.set(&all, ["/d".into(), "/x".into()]);
        assert_eq!((marked(&c, &all), c.at), ("d".into(), Some(3)));
    }

    #[test]
    fn letters_find_names() {
        let all = some(&["apple", "Avocado", "banana", "กล้วย"]);
        assert_eq!(by_letters(&all, "a", None), Some(0));
        assert_eq!(by_letters(&all, "a", Some(0)), Some(1));
        assert_eq!(by_letters(&all, "aa", Some(1)), Some(0), "around the end");
        assert_eq!(by_letters(&all, "av", Some(0)), Some(1));
        assert_eq!(by_letters(&all, "ก", Some(1)), Some(3));
        assert_eq!((by_letters(&all, "x", Some(1)), by_letters(&[], "a", None), by_letters(&all, "", None)), (None, None, None));
    }
}
