//! Files that programs keep things of the user in: lines of fields with tabs between them, with a
//! first line that tells what it is and a last one that tells how many there are. So a file that
//! was cut off or changed by accident is noticed. Such a file is never written over: the user is
//! told, and it is moved aside when they want to go on.

use std::io::{ErrorKind, Write};
use std::time::SystemTime;

use alovira::prelude::*;
use alovira::{CalendarNames, icons, kit};

/// Larger files are neither read nor written.
pub const MOST: usize = 16 << 20;

/// A field without the signs that part fields and lines.
fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n").replace('\t', "\\t").replace('\r', "\\r")
}

fn plain(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut all = s.chars();
    while let Some(c) = all.next() {
        out.push(match c {
            '\\' => match all.next()? {
                '\\' => '\\',
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                _ => return None,
            },
            c => c,
        });
    }
    Some(out)
}

/// The text of a file. `kind` is its first word.
pub fn to_text(kind: &str, rows: impl IntoIterator<Item = Vec<String>>) -> String {
    let mut out = format!("{kind} 1\n");
    let mut count = 0;
    for row in rows {
        out += &row.iter().map(|f| escape(f)).collect::<Vec<_>>().join("\t");
        out.push('\n');
        count += 1;
    }
    out + &format!("end {count}\n")
}

/// What a file held.
#[derive(Debug, PartialEq)]
pub struct Read<T> {
    pub items: Vec<T>,
    /// The first line that is wrong. The items are then those that could still be read.
    pub bad: Option<usize>,
}

/// Reads a text. `item` makes something of the fields of a line, or nothing if they are wrong.
pub fn from_text<T>(kind: &str, text: &str, mut item: impl FnMut(&[String]) -> Option<T>) -> Read<T> {
    let mut read = Read { items: Vec::new(), bad: None };
    let lines: Vec<&str> = text.lines().collect();
    let mut wrong = |i: usize| _ = read.bad.get_or_insert(i + 1);
    let headed = lines.first() == Some(&format!("{kind} 1").as_str());
    if !headed {
        wrong(0);
    }
    let end = lines.last().and_then(|l| l.strip_prefix("end ")?.parse::<usize>().ok()).filter(|_| lines.len() > 1);
    let body = usize::from(headed)..lines.len() - usize::from(end.is_some());
    let count = body.len();
    for i in body {
        let fields: Option<Vec<String>> = lines[i].split('\t').map(plain).collect();
        match fields.and_then(|f| item(&f)) {
            Some(t) => read.items.push(t),
            None => wrong(i),
        }
    }
    if end != Some(count) {
        wrong(lines.len().saturating_sub(1));
    }
    read
}

/// A file, and how it was when this program saw it last.
pub struct Place {
    path: String,
    seen: Option<(u64, Option<SystemTime>)>,
}

impl Place {
    pub fn new(path: impl Into<String>) -> Self {
        Self { path: path.into(), seen: None }
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    fn stamp(&self) -> Option<(u64, Option<SystemTime>)> {
        std::fs::metadata(&self.path).ok().map(|m| (m.len(), m.modified().ok()))
    }

    /// Whether another program has written it since.
    pub fn changed(&self) -> bool {
        self.stamp() != self.seen
    }

    /// Reads it. A file that does not exist is nothing, but one that cannot be read is an error.
    pub fn read(&mut self) -> Result<Option<Vec<u8>>, String> {
        let stamp = self.stamp();
        if stamp.is_some_and(|s| s.0 > MOST as u64) {
            return Err(tr("The file is too large.").into());
        }
        match std::fs::read(&self.path) {
            Ok(bytes) => {
                self.seen = stamp;
                Ok(Some(bytes))
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                self.seen = None;
                Ok(None)
            }
            Err(e) => Err(e.to_string()),
        }
    }

    /// Writes a new file and then puts it in place of the old one, so that one of them is always
    /// whole. What another program wrote in the meantime stays.
    pub fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        if self.changed() {
            return Err(tr("Another window has changed the file.").into());
        }
        if bytes.len() > MOST {
            return Err(tr("The file is too large.").into());
        }
        let new = format!("{}.new", self.path);
        let put = std::fs::File::create(&new).and_then(|mut f| {
            f.write_all(bytes)?;
            f.sync_all()?;
            drop(f);
            std::fs::rename(&new, &self.path)
        });
        put.map_err(|e| e.to_string())?;
        self.seen = self.stamp();
        Ok(())
    }

    /// Gives a damaged file another name, which it returns, so that a new one can be written.
    pub fn set_aside(&mut self) -> Result<String, String> {
        let names = (1..1000).map(|n| if n == 1 { format!("{}.damaged", self.path) } else { format!("{}.damaged-{n}", self.path) });
        let free = names.into_iter().find(|n| std::fs::symlink_metadata(n).is_err()).ok_or("too many damaged files")?;
        std::fs::rename(&self.path, &free).map_err(|e| e.to_string())?;
        self.seen = None;
        Ok(free)
    }
}

/// Why the file of a program is not used.
pub enum Broken {
    /// The system cannot read it.
    Closed(String),
    /// The first line that is wrong, and how many things could be read anyway.
    Damaged(usize, usize),
}

/// What the user wants to do about it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Way {
    Again,
    Aside,
}

/// The screen for a file that is not used.
pub fn broken(ui: &mut Ui, path: &str, b: &Broken) -> Option<Way> {
    let mut way = None;
    Scroll::vertical().id("broken").content_width(kit::PAGE).show(ui, |ui| {
        ui.padded(24.0, |ui| {
            ui.spacing = 14.0;
            let (title, more) = match b {
                Broken::Closed(e) => (tr("The file cannot be read"), e.clone()),
                Broken::Damaged(line, _) => (tr("The file is damaged"), format!("{} {line}", tr("It is wrong from line"))),
            };
            Banner::error(title).text(format!("{path}\n{more}")).show(ui);
            ui.label(tr("Nothing in it was changed. If you have a copy of the file, put it back and try again."));
            if let Broken::Damaged(_, left) = b {
                ui.label(tr("To go on, the file gets another name and stays, and a new one begins with what can still be read."));
                ui.secondary(format!("{} {left}", tr("Entries that can be read:")));
            }
            ui.row(|ui| {
                if ui.add(Button::new(tr("Try again")).icon(icons::REFRESH)).clicked {
                    way = Some(Way::Again);
                }
                if matches!(b, Broken::Damaged(..)) && ui.prominent_button(tr("Set it aside and go on")).clicked {
                    way = Some(Way::Aside);
                }
            });
        });
    });
    way
}

/// Reads the text of a file: what it held, the first wrong line, and how many things were read.
pub type Reader<T> = fn(&str) -> (T, Option<usize>, usize);

/// What a program keeps in a file and writes at every change, with the states before.
pub struct Kept<T> {
    program: &'static str,
    place: Place,
    read: Reader<T>,
    write: fn(&T) -> String,
    pub now: T,
    before: Vec<T>,
    broken: Option<Broken>,
    trouble: Option<String>,
    /// The user was told that closing loses something.
    warned: bool,
}

/// How many changes can be taken back.
const BEFORE: usize = 30;

impl<T: Clone + Default> Kept<T> {
    pub fn new(program: &'static str, path: &str, read: Reader<T>, write: fn(&T) -> String) -> Self {
        let mut k = Self { program, place: Place::new(path), read, write, now: T::default(), before: Vec::new(), broken: None, trouble: None, warned: false };
        k.load();
        k
    }

    fn log(&self, s: &str) {
        rt::log(&format!("{}: {s}", self.program));
    }

    fn load(&mut self) {
        (self.broken, self.trouble, self.warned) = (None, None, false);
        self.before.clear();
        let (now, broken) = match self.place.read() {
            Ok(None) => (T::default(), None),
            Ok(Some(bytes)) => {
                let (now, bad, count) = (self.read)(&String::from_utf8_lossy(&bytes));
                (now, bad.map(|line| Broken::Damaged(line, count)))
            }
            Err(e) => (T::default(), Some(Broken::Closed(e))),
        };
        (self.now, self.broken) = (now, broken);
        match &self.broken {
            Some(Broken::Damaged(line, _)) => self.log(&format!("the file is damaged from line {line}")),
            Some(Broken::Closed(_)) => self.log("cannot read the file"),
            None => {}
        }
    }

    pub fn is_broken(&self) -> bool {
        self.broken.is_some()
    }

    pub fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref()
    }

    fn save(&mut self) {
        self.trouble = self.place.write((self.write)(&self.now).as_bytes()).err();
        self.warned = false;
        if self.trouble.is_some() {
            self.log("cannot save");
        }
    }

    /// Takes what is new and writes it.
    pub fn change(&mut self, new: T) {
        if self.before.len() == BEFORE {
            self.before.remove(0);
        }
        self.before.push(std::mem::replace(&mut self.now, new));
        self.save();
    }

    /// Takes back the last change. Returns whether there was one.
    pub fn undo(&mut self) -> bool {
        let Some(old) = self.before.pop() else { return false };
        self.now = old;
        self.save();
        true
    }

    /// Reads the file again if another program has written it. Returns whether that was so.
    pub fn look_again(&mut self) -> bool {
        let changed = self.broken.is_none() && self.trouble.is_none() && self.place.changed();
        if changed {
            self.load();
        }
        changed
    }

    /// Whether the window may close: everything is saved, or the user knows that it is not.
    pub fn may_close(&mut self) -> bool {
        self.trouble.is_none() || std::mem::replace(&mut self.warned, true)
    }

    /// Shows what is wrong with the file, if something is, in place of the program. Returns whether
    /// it did.
    pub fn show_broken(&mut self, ui: &mut Ui) -> bool {
        let Some(b) = &self.broken else { return false };
        match broken(ui, self.place.path(), b) {
            Some(Way::Again) => self.load(),
            Some(Way::Aside) => match self.place.set_aside() {
                Ok(name) => {
                    self.broken = None;
                    self.log(&format!("set the damaged file aside as {name}"));
                    ui.toast(format!("{} {name}", tr("The damaged file is now")));
                    self.save();
                }
                Err(e) => self.broken = Some(Broken::Closed(e)),
            },
            None => return true,
        }
        ui.ctx.request_repaint();
        true
    }

    /// Says that the last change is not in the file, if so. Returns whether it was read again.
    pub fn show_trouble(&mut self, ui: &mut Ui) -> bool {
        let Some(e) = &self.trouble else { return false };
        let changed = self.place.changed();
        if !Banner::error(tr("Cannot save")).text(e.as_str()).action(tr(if changed { "Load it again" } else { "Try again" })).show(ui) {
            return false;
        }
        if changed {
            self.load();
        } else {
            self.save();
        }
        ui.ctx.request_repaint();
        changed
    }
}

/// A day in a few letters: "23 Dec 2026".
pub fn day_text(names: &CalendarNames, d: Date) -> String {
    format!("{} {} {}", d.day(), names.short_months[usize::from(d.month()) - 1], d.year() + names.year_offset)
}

pub fn today() -> Date {
    Date::from_days((rt::time::local_secs() / 86400) as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Read<Vec<String>> {
        from_text("things", text, |f| (f.len() == 2).then(|| f.to_vec()))
    }

    fn row(a: &str, b: &str) -> Vec<String> {
        vec![a.into(), b.into()]
    }

    #[test]
    fn every_text_comes_back() {
        let rows = vec![row("a\tb\\n", "line\r\nline"), row("", "ภาษาไทย"), row("end 3", "\\")];
        let text = to_text("things", rows.clone());
        assert_eq!(text.lines().count(), 5);
        assert_eq!(read(&text), Read { items: rows, bad: None });
        assert_eq!(read(&to_text("things", [])), Read { items: vec![], bad: None });
    }

    #[test]
    fn damage_is_noticed_and_the_rest_is_read() {
        let whole = to_text("things", [row("a", "1"), row("b", "2"), row("c", "3")]);
        // Every way to cut it off, besides losing only the last line break.
        for end in 0..whole.len() - 1 {
            assert!(read(&whole[..end]).bad.is_some(), "cut off at {end}");
        }
        let cut = read("things 1\na\t1\nb");
        assert_eq!((cut.items.len(), cut.bad), (1, Some(3)));
        assert_eq!(read(&whole.replace("b\t2", "b2")), Read { items: vec![row("a", "1"), row("c", "3")], bad: Some(3) });
        assert_eq!(read(&whole.replace("b\t2\n", "")).bad, Some(4));
        assert_eq!(read(&whole.replace("a\t", "a\\x\t")).bad, Some(2));
        assert_eq!(read(&whole.replace("things 1", "things 2")).bad, Some(1), "one of a later version");
        assert_eq!((read("").bad, read("end 0\n").bad), (Some(1), Some(1)));
    }

    #[test]
    fn files_are_replaced_whole_and_never_written_over() {
        let folder = std::env::temp_dir().join(format!("ochre-keep-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("data").to_str().unwrap().to_owned();
        let mut a = Place::new(&path);
        assert_eq!(a.read(), Ok(None));
        a.write(b"one").unwrap();
        a.write(b"three").unwrap();
        assert!(!a.changed() && std::fs::metadata(format!("{path}.new")).is_err());
        let mut b = Place::new(&path);
        // Before it was read, a file that is there belongs to somebody else.
        assert!(b.write(b"x").is_err());
        assert_eq!(b.read(), Ok(Some(b"three".to_vec())));
        b.write(b"other").unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(&path, b"longer than before").unwrap();
        assert!(a.write(b"mine").is_err());
        assert_eq!(a.read(), Ok(Some(b"longer than before".to_vec())));
        assert!(a.set_aside().unwrap().ends_with("data.damaged"));
        a.write(b"new").unwrap();
        assert!(a.set_aside().unwrap().ends_with("data.damaged-2"));
        assert_eq!(std::fs::read(format!("{path}.damaged")).unwrap(), b"longer than before");
        assert!(a.write(&vec![0; MOST + 1]).is_err());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn changes_are_kept_and_taken_back() {
        let path = std::env::temp_dir().join(format!("ochre-kept-{}", std::process::id())).to_str().unwrap().to_owned();
        let open = || {
            let from = |t: &str| {
                let r = read(t);
                (r.items.len(), r.bad, r.items.len())
            };
            Kept::<usize>::new("test", &path, from, |n| to_text("things", (0..*n).map(|_| row("a", "b"))))
        };
        let mut a = open();
        a.change(2);
        a.change(3);
        assert!(open().now == 3 && a.undo() && open().now == 2);
        let mut b = open();
        b.change(5);
        // The other one does not write over it, and may only close when the user knows.
        a.change(9);
        assert!(a.trouble().is_some() && !a.may_close() && a.may_close() && open().now == 5);
        std::fs::write(&path, "things 1\na\tb\n").unwrap();
        let damaged = open();
        assert!(damaged.is_broken() && damaged.now == 1);
        std::fs::remove_file(&path).unwrap();
    }
}
