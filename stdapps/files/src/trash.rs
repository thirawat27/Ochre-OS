//! The trash: where files go that somebody deletes, so that they can be put back.
//!
//! Everything is in one folder, `/home/.trash`, that only its owner can look into:
//!
//! ```text
//! /home/.trash/index                          what was where, a text
//! /home/.trash/items/1798022520-1/notes.txt   what was thrown away, each in a folder of its own
//! ```
//!
//! The index has a line for each: the name of that folder, the time in seconds since 1970 (UTC) and
//! the path it had, with a tab between them. In the path `\\` stands for a backslash, `\t` for a tab
//! and `\n` for a new line. Lines that begin with `#` and those that make no sense are skipped.
//!
//! Several programs may use the trash at the same time. So a folder in `items` belongs to the one
//! that made it, and lines are only added at the end, before the file moves. A line whose folder is
//! gone does not count; [`Trash::empty`] clears them away. Something in `items` without a line goes
//! back to the home folder.
//!
//! What lies on the disk of the home folder is only renamed. From another one it has to be copied.

use std::collections::HashMap;

use abi::{err, open};
use rt::fs;

use crate::names::{free_name, name_of, parent};
use crate::work::{Control, exists, make_folders, relocate, remove};

/// The folder of the trash.
pub const FOLDER: &str = "/home/.trash";

/// Longest index that is read.
const MOST: u64 = 16 << 20;

/// Something in the trash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// Name of its folder in `items`.
    pub id: String,
    /// When it was thrown away, in seconds since 1970.
    pub time: u64,
    /// The path it had.
    pub from: String,
    /// Where it is now.
    pub path: String,
}

#[derive(Clone, Debug)]
pub struct Trash {
    folder: String,
}

impl Default for Trash {
    fn default() -> Self {
        Self::at(FOLDER)
    }
}

impl Trash {
    /// A trash in another folder.
    pub fn at(folder: &str) -> Self {
        Self { folder: folder.into() }
    }

    fn items(&self) -> String {
        format!("{}/items", self.folder)
    }

    fn index(&self) -> String {
        format!("{}/index", self.folder)
    }

    /// Whether a path is the trash or something in it.
    pub fn holds(&self, path: &str) -> bool {
        crate::names::is_in(path, &self.folder)
    }

    fn prepare(&self) -> Result<(), isize> {
        if !exists(&self.folder) {
            make_folders(&self.folder)?;
            // Nobody else has to know what was deleted.
            _ = rt::user::chmod(&self.folder, 0o700);
        }
        make_folders(&self.items())
    }

    /// Moves something into the trash. Returns its `id`.
    pub fn put(&self, path: &str, control: &mut Control) -> Result<String, isize> {
        if self.holds(path) || self.holds_me(path) {
            return Err(-err::EINVAL);
        }
        fs::lstat(path)?;
        self.prepare()?;
        let now = rt::time::now_ms() / 1000;
        let (id, folder) = self.reserve(now)?;
        let to = fs::join(&folder, name_of(path));
        let done = self.note(&id, now, path).and_then(|()| relocate(path, &to, control));
        if let Err(e) = done {
            _ = fs::remove(&folder);
            return Err(e);
        }
        Ok(id)
    }

    /// The trash cannot go into itself.
    fn holds_me(&self, path: &str) -> bool {
        crate::names::is_in(&self.folder, path)
    }

    /// Makes a folder that nobody else has.
    fn reserve(&self, now: u64) -> Result<(String, String), isize> {
        for n in 1..100_000 {
            let id = format!("{now}-{n}");
            let folder = format!("{}/{id}", self.items());
            match fs::mkdir(&folder) {
                Ok(()) => return Ok((id, folder)),
                Err(e) if e == -err::EEXIST => {}
                Err(e) => return Err(e),
            }
        }
        Err(-err::EEXIST)
    }

    fn note(&self, id: &str, time: u64, path: &str) -> Result<(), isize> {
        let index = self.index();
        let head = if exists(&index) { "" } else { "# Ochre trash: folder in items, time, path\n" };
        // In one piece, so that lines of two programs do not mix.
        fs::File::open(&index, open::WRITE | open::CREATE | open::APPEND)?.write_all(format!("{head}{id}\t{time}\t{}\n", escape(path)).as_bytes())
    }

    fn notes(&self) -> HashMap<String, (u64, String)> {
        let index = self.index();
        if fs::stat(&index).map_or(true, |s| s.size > MOST) {
            return HashMap::new();
        }
        fs::read_to_string(&index).unwrap_or_default().lines().filter_map(read_line).collect()
    }

    /// What is in there, the latest first.
    pub fn list(&self) -> Vec<Item> {
        let mut notes = self.notes();
        let mut all: Vec<Item> = Vec::new();
        for d in fs::read_dir(&self.items()).unwrap_or_default().iter().filter(|d| d.is_dir != 0) {
            let id = d.name().to_owned();
            let folder = format!("{}/{id}", self.items());
            let Some(name) = fs::read_dir(&folder).unwrap_or_default().iter().map(|f| f.name().to_owned()).find(|n| n != "." && n != "..") else { continue };
            let (time, from) = notes.remove(&id).unwrap_or_else(|| (d.mtime, format!("/home/{name}")));
            all.push(Item { path: format!("{folder}/{name}"), id, time, from });
        }
        all.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| crate::names::compare(&a.from, &b.from)));
        all
    }

    pub fn is_empty(&self) -> bool {
        self.list().is_empty()
    }

    /// Puts something back to where it was, under another name if that place is taken. Returns its
    /// path.
    pub fn put_back(&self, id: &str, control: &mut Control) -> Result<String, isize> {
        let item = self.list().into_iter().find(|i| i.id == id).ok_or(-err::ENOENT)?;
        let folder = parent(&item.from);
        make_folders(folder)?;
        let is_dir = fs::lstat(&item.path)?.is_dir != 0;
        let to = fs::join(folder, &free_name(name_of(&item.from), is_dir, |n| exists(&fs::join(folder, n))));
        relocate(&item.path, &to, control)?;
        _ = fs::remove(parent(&item.path));
        Ok(to)
    }

    /// Deletes something for good.
    pub fn delete(&self, id: &str, control: &mut Control) -> Result<(), isize> {
        if id.is_empty() || id.contains('/') || id.starts_with('.') {
            return Err(-err::EINVAL);
        }
        remove(&format!("{}/{id}", self.items()), control)
    }

    /// Deletes everything for good.
    pub fn empty(&self, control: &mut Control) -> Result<(), isize> {
        for d in fs::read_dir(&self.items()).unwrap_or_default() {
            if d.name() != "." && d.name() != ".." {
                remove(&fs::join(&self.items(), d.name()), control)?;
            }
        }
        // A line of something that another program throws away just now would be lost, and it would
        // go back to the home folder.
        match fs::remove(&self.index()) {
            Err(e) if e != -err::ENOENT => Err(e),
            _ => Ok(()),
        }
    }
}

fn escape(path: &str) -> String {
    path.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n")
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next() {
                Some('t') => '\t',
                Some('n') => '\n',
                Some(c) => c,
                None => '\\',
            },
            c => c,
        });
    }
    out
}

fn read_line(line: &str) -> Option<(String, (u64, String))> {
    let mut parts = line.splitn(3, '\t');
    let (id, time, path) = (parts.next()?, parts.next()?.parse().ok()?, unescape(parts.next()?));
    // Somebody may have written it by hand: things only go back to where a path can be.
    let good = !line.starts_with('#') && path.starts_with('/') && !path.split('/').any(|p| p == "..") && !name_of(&path).is_empty();
    good.then(|| (id.to_owned(), (time, path)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work::tests::Folder;

    #[test]
    fn a_line_keeps_any_path() {
        for path in ["/home/a.txt", "/home/a\tb\\n\nc", "/home/ไทย \\"] {
            let line = format!("7-1\t99\t{}", escape(path));
            assert_eq!(read_line(&line), Some(("7-1".into(), (99, path.into()))));
            assert!(!line.contains('\n'));
        }
        for bad in ["", "# a\t1\t/b", "1\tx\t/a", "1\t2", "1\t2\ta", "1\t2\t/a/../b", "1\t2\t/"] {
            assert_eq!(read_line(bad), None, "{bad}");
        }
    }

    #[test]
    fn what_is_thrown_away_comes_back() {
        let t = Folder::new("trash");
        let trash = Trash::at(&t.path(".trash"));
        let c = &mut Control::default();
        t.write("a.txt", "one");
        let first = trash.put(&t.path("a.txt"), c).unwrap();
        t.write("a.txt", "two");
        let second = trash.put(&t.path("a.txt"), c).unwrap();
        t.write("dir/sub/x", "x");
        let folder = trash.put(&t.path("dir"), c).unwrap();
        assert_eq!(trash.list().len(), 3);
        assert!(!exists(&t.path("a.txt")) && !exists(&t.path("dir")));

        assert_eq!(trash.put_back(&first, c), Ok(t.path("a.txt")));
        assert_eq!(trash.put_back(&second, c), Ok(t.path("a (2).txt")), "the place is taken");
        assert_eq!(trash.put_back(&folder, c), Ok(t.path("dir")));
        assert_eq!([t.read("a.txt"), t.read("a (2).txt"), t.read("dir/sub/x")], ["one", "two", "x"]);
        assert!(trash.is_empty());
        assert_eq!(trash.put_back(&first, c), Err(-err::ENOENT));
    }

    #[test]
    fn a_folder_that_is_gone_is_made_again() {
        let t = Folder::new("trash-gone");
        let (trash, c) = (Trash::at(&t.path(".trash")), &mut Control::default());
        t.write("deep/er/x", "x");
        let id = trash.put(&t.path("deep/er/x"), c).unwrap();
        remove(&t.path("deep"), c).unwrap();
        assert_eq!(trash.put_back(&id, c), Ok(t.path("deep/er/x")));
    }

    #[test]
    fn the_trash_does_not_eat_itself() {
        let t = Folder::new("trash-self");
        let (trash, c) = (Trash::at(&t.path("in/.trash")), &mut Control::default());
        t.write("in/x", "x");
        let id = trash.put(&t.path("in/x"), c).unwrap();
        for path in [t.path("in"), t.path("in/.trash"), trash.list()[0].path.clone()] {
            assert_eq!(trash.put(&path, c), Err(-err::EINVAL), "{path}");
        }
        for id in ["", "..", "a/b", "../items"] {
            assert_eq!(trash.delete(id, c), Err(-err::EINVAL));
        }
        assert_eq!(trash.delete(&id, c), Ok(()));
        assert!(trash.is_empty());
    }

    #[test]
    fn a_lost_index_loses_no_files() {
        let t = Folder::new("trash-index");
        let (trash, c) = (Trash::at(&t.path(".trash")), &mut Control::default());
        t.write("a", "a");
        trash.put(&t.path("a"), c).unwrap();
        t.write(".trash/index", "\0\u{fffd}\tgarbage\n\n\t\t\t");
        let all = trash.list();
        assert_eq!((all.len(), all[0].from.as_str()), (1, "/home/a"));
        assert_eq!(trash.empty(c), Ok(()));
        assert!(trash.is_empty() && !exists(&t.path(".trash/index")));
    }
}
