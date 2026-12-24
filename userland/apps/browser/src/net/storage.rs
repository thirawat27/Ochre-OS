//! What sites keep with `localStorage`: a file for each origin, readable only by the user. All
//! tabs share it.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use web::script::{MAX_STORAGE, Storage};

const DIR: &str = "/home/.browser/storage";
/// Files at most: any number of sites could fill the disk together.
const MAX_FILES: usize = 256;
/// Some pages write with every key: the file is not written for each.
const SAVE_EVERY: Duration = Duration::from_secs(2);

/// For the scripts of a page.
pub const LOCAL: Storage = Storage { get, keys, set };

#[derive(Default)]
struct Site {
    items: BTreeMap<String, String>,
    size: usize,
    changed: bool,
}

impl Site {
    /// A line for each value, with its name before a tab.
    fn parse(text: &str) -> Site {
        let items: BTreeMap<_, _> = text.lines().filter_map(|l| l.split_once('\t')).map(|(k, v)| (plain(k), plain(v))).collect();
        Site { size: items.iter().map(|(k, v)| k.len() + v.len()).sum(), items, changed: false }
    }

    fn text(&self) -> String {
        self.items.iter().map(|(k, v)| format!("{}\t{}\n", escaped(k), escaped(v))).collect()
    }

    fn set(&mut self, key: &str, value: Option<&str>) -> bool {
        let old = self.items.get(key).map_or(0, |v| key.len() + v.len());
        let size = self.size - old + value.map_or(0, |v| key.len() + v.len());
        // Taking something away always works.
        if size > MAX_STORAGE && value.is_some() {
            return false;
        }
        if self.items.get(key).map(String::as_str) != value {
            match value {
                Some(v) => self.items.insert(key.into(), v.into()),
                None => self.items.remove(key),
            };
            (self.size, self.changed) = (size, true);
        }
        true
    }
}

fn escaped(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r")
}

fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut all = s.chars();
    while let Some(c) = all.next() {
        out.push(match c {
            '\\' => match all.next() {
                Some('t') => '\t',
                Some('n') => '\n',
                Some('r') => '\r',
                Some(c) => c,
                None => break,
            },
            c => c,
        });
    }
    out
}

/// The file of an origin such as `https://a.test:81`: no two have the same.
fn file(origin: &str) -> String {
    let name: String = origin.replace("://", ",").chars().map(|c| if c.is_ascii_alphanumeric() || "-_.,".contains(c) { c } else { '=' }).collect();
    format!("{DIR}/{name}.tsv")
}

fn sites() -> MutexGuard<'static, HashMap<String, Site>> {
    static SITES: OnceLock<Mutex<HashMap<String, Site>>> = OnceLock::new();
    SITES.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner)
}

fn with<T>(origin: &str, f: impl FnOnce(&mut Site) -> T) -> T {
    let mut all = sites();
    if !all.contains_key(origin) {
        let text = rt::fs::read(&file(origin)).map(|d| String::from_utf8_lossy(&d).into_owned()).unwrap_or_default();
        all.insert(origin.to_string(), Site::parse(&text));
    }
    f(all.get_mut(origin).expect("it was put there"))
}

fn get(origin: &str, key: &str) -> Option<String> {
    with(origin, |s| s.items.get(key).cloned())
}

fn keys(origin: &str) -> Vec<String> {
    with(origin, |s| s.items.keys().cloned().collect())
}

fn set(origin: &str, key: &str, value: Option<&str>) -> bool {
    with(origin, |s| s.set(key, value))
}

/// Writes what changed: now, or on a thread of its own if the last time was a while ago.
pub fn save(now: bool) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    if now {
        return write();
    }
    if !sites().values().any(|s| s.changed) {
        return;
    }
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if last.is_none_or(|l| l.elapsed() >= SAVE_EVERY) {
        *last = Some(Instant::now());
        // Without a thread it is written when the Browser closes.
        let _ = std::thread::Builder::new().spawn(write);
    }
}

fn write() {
    // Two threads must not write the same file.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let changed: Vec<(String, String)> = {
        let mut all = sites();
        all.iter_mut().filter_map(|(o, s)| std::mem::take(&mut s.changed).then(|| (file(o), s.text()))).collect()
    };
    if changed.is_empty() {
        return;
    }
    if !rt::fs::exists(DIR) {
        let _ = rt::fs::mkdir(DIR);
    }
    let _ = rt::user::chmod(DIR, 0o700);
    let mut count = rt::fs::read_dir(DIR).map_or(0, |d| d.len());
    for (path, text) in changed {
        let is_new = !rt::fs::exists(&path);
        if is_new && (count >= MAX_FILES || text.is_empty()) {
            continue;
        }
        count += usize::from(is_new);
        let tmp = format!("{path}.tmp");
        if let Err(e) = rt::fs::write(&tmp, text.as_bytes()).and_then(|()| rt::fs::rename(&tmp, &path)) {
            rt::println!("browser: cannot save what a site keeps: {}", abi::err::name(e));
        }
    }
}

/// Forgets everything, also on disk.
pub fn clear() {
    sites().clear();
    for d in rt::fs::read_dir(DIR).unwrap_or_default() {
        let _ = rt::fs::remove(&format!("{DIR}/{}", d.name()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_come_back_from_the_file() {
        let mut s = Site::default();
        for (k, v) in [("a\tb", "1\n2\r\\n"), ("", ""), ("ก", "ไทย"), ("gone", "x")] {
            assert!(s.set(k, Some(v)));
        }
        assert!(s.set("gone", None) && s.changed);
        let back = Site::parse(&s.text());
        assert_eq!((back.items, back.size), (s.items, s.size));
        assert!(Site::parse("no tab\n\\").items.is_empty());
    }

    #[test]
    fn a_site_has_a_limit_and_a_file_of_its_own() {
        let mut s = Site::default();
        assert!(s.set("k", Some(&"x".repeat(MAX_STORAGE - 1))));
        assert!(!s.set("l", Some("x")) && !s.set("k", Some(&"x".repeat(MAX_STORAGE))));
        assert!(s.set("k", Some("y")) && s.set("l", Some("x")));
        assert_eq!(s.size, 4);
        assert_eq!(file("https://a.test:81"), "/home/.browser/storage/https,a.test=81.tsv");
        assert!(!file("http://../../x").trim_start_matches(DIR).trim_start_matches('/').contains('/'));
    }
}
