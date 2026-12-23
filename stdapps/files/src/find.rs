//! Finds files by their names and by what is written in them, in a thread.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use rt::fs;

use crate::folder::Entry;
use crate::names::{name_of, parent};

/// More are not shown.
pub const MOST: usize = 2000;
/// Larger files are not read.
const LARGEST: u64 = 4 << 20;

pub struct Search {
    stop: Arc<AtomicBool>,
    news: Receiver<Vec<Entry>>,
    /// Still looking.
    pub runs: bool,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Search {
    /// Looks in a folder and all below it.
    pub fn new(folder: &str, words: &str, contents: bool, hidden: bool) -> Self {
        let (tell, news) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (folder, words, ends) = (folder.to_owned(), words.to_owned(), stop.clone());
        std::thread::spawn(move || {
            look(&folder, &words, contents, hidden, &ends, &tell);
            // The end is known by the closed channel.
            drop(tell);
            alovira::waker().wake();
        });
        Self { stop, news, runs: true }
    }

    /// Moves what was found to `to`. Returns whether something is new.
    pub fn take(&mut self, to: &mut Vec<Entry>) -> bool {
        let before = (to.len(), self.runs);
        loop {
            match self.news.try_recv() {
                Ok(some) => to.extend(some),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(_) => {
                    self.runs = false;
                    break;
                }
            }
        }
        before != (to.len(), self.runs)
    }
}

fn look(folder: &str, words: &str, contents: bool, hidden: bool, stop: &AtomicBool, tell: &Sender<Vec<Entry>>) {
    let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return;
    }
    // Near ones first.
    let mut open = VecDeque::from([folder.to_owned()]);
    let (mut found, mut count, mut told) = (Vec::new(), 0, Instant::now());
    while let Some(dir) = open.pop_front() {
        for d in fs::read_dir(&dir).unwrap_or_default() {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let name = d.name();
            if matches!(name, "." | "..") || (name.starts_with('.') && !hidden) {
                continue;
            }
            let path = fs::join(&dir, name);
            let is_dir = d.is_dir != 0;
            let line = if fits(name, &words) {
                Some(String::new())
            } else if contents && !is_dir && d.size <= LARGEST {
                fs::read(&path).ok().and_then(|b| line_with(&b, &words))
            } else {
                None
            };
            if let Some(line) = line {
                found.push(Entry { name: name.into(), path: path.clone(), is_dir, size: d.size, time: d.mtime, note: line, trashed: None });
                count += 1;
            }
            // A link could lead back to here.
            if is_dir && fs::lstat(&path).is_ok_and(|s| s.is_link == 0) {
                open.push_back(path);
            }
            if count >= MOST {
                break;
            }
        }
        if (told.elapsed() > Duration::from_millis(100) || count >= MOST) && !found.is_empty() {
            if tell.send(std::mem::take(&mut found)).is_err() {
                return;
            }
            alovira::waker().wake();
            told = Instant::now();
        }
        if count >= MOST {
            return;
        }
    }
    _ = tell.send(found);
}

fn fits(name: &str, words: &[String]) -> bool {
    let name = name.to_lowercase();
    words.iter().all(|w| name.contains(w.as_str()))
}

/// The first line of a text with all the words in it. Files that are no texts have none.
fn line_with(bytes: &[u8], words: &[String]) -> Option<String> {
    if bytes[..bytes.len().min(4096)].contains(&0) {
        return None;
    }
    let text = String::from_utf8_lossy(bytes);
    let line = text.lines().find(|l| fits(l, words))?.trim();
    Some(line.chars().filter(|c| !c.is_control()).take(120).collect())
}

/// Where something was found, as seen from the folder that was looked in.
pub fn place(path: &str, folder: &str) -> String {
    let up = parent(path);
    match up.strip_prefix(folder.trim_end_matches('/')).map(|p| p.trim_start_matches('/')) {
        Some("") => name_of(folder).to_owned(),
        Some(rest) => rest.to_owned(),
        None => up.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work::tests::Folder;

    fn all(t: &Folder, words: &str, contents: bool, hidden: bool) -> Vec<String> {
        let (tell, news) = channel();
        look(&t.path(""), words, contents, hidden, &AtomicBool::new(false), &tell);
        drop(tell);
        let mut names: Vec<String> = news.iter().flatten().map(|e| format!("{}:{}", e.name, e.note)).collect();
        names.sort();
        names
    }

    #[test]
    fn names_and_contents_are_found() {
        let t = Folder::new("find");
        t.write("Red apple.txt", "");
        t.write("d/e/apple red", "");
        t.write("d/list", "one\n  A red  APPLE\n");
        t.write("d/data", "\0 red apple");
        t.write(".apple red", "");
        assert_eq!(all(&t, "apple RED", false, false), ["Red apple.txt:", "apple red:"]);
        assert_eq!(all(&t, "apple red", true, true), [".apple red:", "Red apple.txt:", "apple red:", "list:A red  APPLE"]);
        assert!(all(&t, "  ", true, true).is_empty() && all(&t, "pear", true, true).is_empty());
    }

    #[test]
    fn places_are_short() {
        assert_eq!(place("/home/a/b/x", "/home"), "a/b");
        assert_eq!(place("/home/x", "/home"), "home");
        assert_eq!(place("/home/a/x", "/"), "home/a");
        assert_eq!(place("/tmp/x", "/home"), "/tmp");
    }
}
