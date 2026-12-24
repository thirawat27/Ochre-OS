//! The files that OPEN opened.

use std::collections::BTreeMap;

use crate::run::field;
use crate::value::{Fault, Res, say};
use crate::{MAX_FILES, MAX_TEXT, Mode, Stream, System};

struct File {
    name: String,
    stream: Box<dyn Stream>,
    mode: Mode,
    /// A line that EOF had to read already.
    next: Option<String>,
    /// What INPUT # left of a line.
    rest: Option<String>,
    column: usize,
}

#[derive(Default)]
pub struct Files(BTreeMap<i64, File>);

impl std::fmt::Debug for Files {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.0.iter().map(|(n, f)| (n, &f.name))).finish()
    }
}

impl File {
    fn fail(&self, why: String) -> Fault {
        Fault::Say(format!("{}: {why}", self.name))
    }

    fn read(&mut self) -> Res<Option<String>> {
        if let Some(line) = self.next.take() {
            return Ok(Some(line));
        }
        self.stream.line(MAX_TEXT).map_err(|e| self.fail(e))
    }

    fn line(&mut self) -> Res<String> {
        match self.rest.take() {
            Some(rest) => Ok(rest),
            None => self.read()?.ok_or_else(|| self.fail("the file has no more lines; EOF(n) tells that before".into())),
        }
    }
}

impl Files {
    fn get(&mut self, n: i64) -> Res<&mut File> {
        self.0.get_mut(&n).ok_or_else(|| Fault::Say(format!("file #{n} is not open")))
    }

    fn reader(&mut self, n: i64) -> Res<&mut File> {
        let f = self.get(n)?;
        if f.mode == Mode::Input { Ok(f) } else { say(format!("file #{n} is open for writing, not for INPUT")) }
    }

    fn writer(&mut self, n: i64) -> Res<&mut File> {
        let f = self.get(n)?;
        if f.mode == Mode::Input { say(format!("file #{n} is open for INPUT, not for writing")) } else { Ok(f) }
    }

    pub fn open(&mut self, n: i64, path: &str, mode: Mode, system: &mut dyn System) -> Res<()> {
        if !(1..=255).contains(&n) {
            return say("the number of a file goes from 1 to 255");
        }
        if self.0.contains_key(&n) {
            return say(format!("file #{n} is open already"));
        }
        if self.0.len() >= MAX_FILES {
            return say(format!("{MAX_FILES} files are open already"));
        }
        let stream = system.open(path, mode).map_err(|e| Fault::Say(format!("{path}: {e}")))?;
        self.0.insert(n, File { name: path.into(), stream, mode, next: None, rest: None, column: 0 });
        Ok(())
    }

    pub fn close(&mut self, n: i64) -> Res<()> {
        // One that is not open is as it should be.
        let Some(mut f) = self.0.remove(&n) else { return Ok(()) };
        if f.mode == Mode::Input { Ok(()) } else { f.stream.finish().map_err(|e| f.fail(e)) }
    }

    /// Closes all of them, and tells the first error.
    pub fn close_all(&mut self) -> Res<()> {
        let numbers: Vec<i64> = self.0.keys().copied().collect();
        // Every one is closed, also after one that failed.
        let mut done = Ok(());
        for n in numbers {
            done = done.and(self.close(n));
        }
        done
    }

    pub fn free(&self) -> i64 {
        (1..).find(|n| !self.0.contains_key(n)).unwrap_or(1)
    }

    pub fn is_over(&mut self, n: i64) -> Res<bool> {
        let f = self.reader(n)?;
        if f.rest.is_none() && f.next.is_none() {
            f.next = f.read()?;
        }
        Ok(f.rest.is_none() && f.next.is_none())
    }

    pub fn line(&mut self, n: i64) -> Res<String> {
        self.reader(n)?.line()
    }

    /// The next value, up to a comma or the end of its line.
    pub fn field(&mut self, n: i64) -> Res<String> {
        let f = self.reader(n)?;
        let line = f.line()?;
        let (value, rest) = field(&line);
        f.rest = rest.map(str::to_owned);
        Ok(value)
    }

    pub fn column(&mut self, n: i64) -> Res<&mut usize> {
        Ok(&mut self.writer(n)?.column)
    }

    pub fn write(&mut self, n: i64, text: &str) -> Res<()> {
        let f = self.writer(n)?;
        f.stream.write(text).map_err(|e| f.fail(e))
    }
}
