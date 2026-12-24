//! A system for tests: files, programs and the user are only in memory, so that no script can do
//! anything to the computer.
#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use basiclang::{Basic, Ended, Mode, Now, Problem, Stream, System};

type Disk = Rc<RefCell<BTreeMap<String, Option<String>>>>;

#[derive(Default)]
pub struct Fake {
    pub shown: String,
    pub typed: VecDeque<String>,
    /// Files, and folders without a text.
    pub disk: Disk,
    pub folder: String,
    pub env: BTreeMap<String, String>,
    /// What was asked of the shell and of programs.
    pub ran: Vec<String>,
    pub told: Vec<String>,
    /// Ctrl+C comes after so many looks.
    pub patience: Option<u32>,
    pub slept: f64,
}

struct Open {
    disk: Disk,
    path: String,
    lines: VecDeque<String>,
    broken: bool,
}

impl Stream for Open {
    fn line(&mut self, _: usize) -> Result<Option<String>, String> {
        Ok(self.lines.pop_front())
    }

    fn write(&mut self, text: &str) -> Result<(), String> {
        if let Some(Some(f)) = self.disk.borrow_mut().get_mut(&self.path) {
            f.push_str(text);
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<(), String> {
        if self.broken { Err("the disk is full".into()) } else { Ok(()) }
    }
}

impl Fake {
    pub fn new() -> Self {
        let f = Self { folder: "/home".into(), patience: Some(20_000), ..Self::default() };
        for d in ["/", "/home", "/tmp"] {
            f.disk.borrow_mut().insert(d.into(), None);
        }
        f
    }

    pub fn typing(lines: &[&str]) -> Self {
        Self { typed: lines.iter().map(|l| (*l).into()).collect(), ..Self::new() }
    }

    pub fn put(&self, path: &str, text: &str) {
        self.disk.borrow_mut().insert(path.into(), Some(text.into()));
    }

    pub fn file(&self, path: &str) -> Option<String> {
        self.disk.borrow().get(path).cloned().flatten()
    }

    fn path(&self, p: &str) -> String {
        let whole = if p.starts_with('/') { p.to_owned() } else { format!("{}/{p}", self.folder) };
        let parts: Vec<&str> = whole.split('/').filter(|c| !c.is_empty() && *c != ".").collect();
        format!("/{}", parts.join("/"))
    }

    fn there(&self, p: &str) -> Result<(), String> {
        if self.disk.borrow().contains_key(p) { Ok(()) } else { Err("it is not there".into()) }
    }

    fn parent(&self, p: &str) -> Result<(), String> {
        let folder = p.rsplit_once('/').map_or("/", |f| if f.0.is_empty() { "/" } else { f.0 });
        if self.disk.borrow().get(folder).is_some_and(Option::is_none) { Ok(()) } else { Err("there is no such folder".into()) }
    }

    /// Echoes what it was asked, and fails if that begins with `false`.
    fn program(&mut self, what: String, keep: Option<usize>) -> Result<(i32, String), String> {
        if what.starts_with("nothing") {
            return Err("nothing: command not found".into());
        }
        if let Some(path) = what.strip_prefix("tar -czf ").and_then(|r| r.split(' ').next()) {
            self.put(path, "packed");
        }
        let status = i32::from(what.starts_with("false"));
        self.ran.push(what.clone());
        Ok((status, if keep.is_some() { format!("<{what}>\n") } else { String::new() }))
    }
}

impl System for Fake {
    fn stopped(&mut self) -> bool {
        match &mut self.patience {
            Some(0) => true,
            Some(n) => {
                *n -= 1;
                false
            }
            None => false,
        }
    }

    fn print(&mut self, text: &str) -> Result<(), String> {
        // Random scripts may print without end.
        if self.shown.len() < 1 << 20 {
            self.shown.push_str(text);
        }
        Ok(())
    }

    fn is_terminal(&mut self) -> bool {
        false
    }

    fn read_line(&mut self, _: usize) -> Result<Option<String>, String> {
        Ok(self.typed.pop_front())
    }

    fn env(&mut self, name: &str) -> Option<String> {
        self.env.get(name).cloned()
    }

    fn set_env(&mut self, name: &str, value: &str) -> Result<(), String> {
        self.env.insert(name.into(), value.into());
        Ok(())
    }

    fn now(&mut self) -> Now {
        Now { year: 2026, month: 12, day: 24, hour: 18, minute: 30, second: 5, milli: 250 }
    }

    fn sleep(&mut self, seconds: f64) {
        self.slept += seconds;
    }

    fn random(&mut self) -> u64 {
        42
    }

    fn open(&mut self, path: &str, mode: Mode) -> Result<Box<dyn Stream>, String> {
        let path = self.path(path);
        let old = self.file(&path);
        if mode == Mode::Input && old.is_none() {
            return Err("it is not there".into());
        }
        self.parent(&path)?;
        let lines = old.as_deref().unwrap_or_default().lines().map(str::to_owned).collect();
        if mode == Mode::Output || old.is_none() {
            self.put(&path, "");
        }
        Ok(Box::new(Open { disk: self.disk.clone(), broken: path.contains("full"), path, lines }))
    }

    fn read_file(&mut self, path: &str, _: usize) -> Result<String, String> {
        self.file(&self.path(path)).ok_or_else(|| "it is not there".into())
    }

    fn write_file(&mut self, path: &str, text: &str, append: bool) -> Result<(), String> {
        let path = self.path(path);
        self.parent(&path)?;
        let old = if append { self.file(&path).unwrap_or_default() } else { String::new() };
        self.put(&path, &(old + text));
        Ok(())
    }

    fn look(&mut self, path: &str) -> Option<(bool, u64)> {
        self.disk.borrow().get(&self.path(path)).map(|f| (f.is_none(), f.as_ref().map_or(0, |t| t.len() as u64)))
    }

    fn list(&mut self, folder: &str) -> Result<Vec<String>, String> {
        let folder = self.path(folder);
        self.there(&folder)?;
        let front = if folder == "/" { folder } else { folder + "/" };
        Ok(self.disk.borrow().keys().filter_map(|k| k.strip_prefix(&front)).filter(|n| !n.is_empty() && !n.contains('/')).map(str::to_owned).collect())
    }

    fn copy(&mut self, from: &str, to: &str) -> Result<(), String> {
        let text = self.read_file(from, 0)?;
        self.write_file(to, &text, false)
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        let (from, to) = (self.path(from), self.path(to));
        self.parent(&to)?;
        let old = self.disk.borrow_mut().remove(&from).ok_or("it is not there")?;
        self.disk.borrow_mut().insert(to, old);
        Ok(())
    }

    fn delete(&mut self, path: &str) -> Result<(), String> {
        let path = self.path(path);
        self.there(&path)?;
        self.disk.borrow_mut().remove(&path);
        Ok(())
    }

    fn mkdir(&mut self, path: &str) -> Result<(), String> {
        let path = self.path(path);
        self.parent(&path)?;
        self.disk.borrow_mut().insert(path, None);
        Ok(())
    }

    fn rmdir(&mut self, path: &str) -> Result<(), String> {
        if self.list(path)?.is_empty() { self.delete(path) } else { Err("it is not empty".into()) }
    }

    fn chdir(&mut self, path: &str) -> Result<(), String> {
        let path = self.path(path);
        self.there(&path)?;
        self.folder = path;
        Ok(())
    }

    fn curdir(&mut self) -> String {
        self.folder.clone()
    }

    fn shell(&mut self, line: &str, keep: Option<usize>) -> Result<(i32, String), String> {
        self.program(line.into(), keep)
    }

    fn run(&mut self, words: &[String], keep: Option<usize>) -> Result<(i32, String), String> {
        self.program(words.join(" "), keep)
    }

    fn http_get(&mut self, url: &str, _: usize) -> Result<String, String> {
        if url.starts_with("http") { Ok(format!("page of {url}")) } else { Err("this is no address".into()) }
    }

    fn notify(&mut self, title: &str, text: &str) -> Result<(), String> {
        self.told.push(format!("{title}|{text}"));
        Ok(())
    }

    fn message(&mut self, text: &str, title: &str) -> Result<(), String> {
        self.notify(title, text)
    }

    fn ask(&mut self, text: &str, title: &str) -> Result<bool, String> {
        self.notify(title, text)?;
        Ok(text.ends_with('?'))
    }

    fn ask_text(&mut self, text: &str, title: &str, usual: &str) -> Result<Option<String>, String> {
        self.notify(title, text)?;
        Ok(Some(usual.to_uppercase()).filter(|u| !u.is_empty()))
    }
}

/// Runs a script as the program does.
pub fn play(source: &str, args: &[&str], system: &mut Fake) -> Ended {
    let mut b = Basic::new(args.iter().map(|a| (*a).into()).collect());
    match b.add(source) {
        Ok(from) => {
            let ended = b.run(from, system);
            match b.finish() {
                Err(e) if ended == Ended::Done => Ended::Failed(Problem::new(0, e)),
                _ => ended,
            }
        }
        Err(p) => Ended::Failed(p),
    }
}

/// What a script prints. It has to come to its end.
pub fn shown(source: &str) -> String {
    let mut f = Fake::new();
    let ended = play(source, &["test.bas"], &mut f);
    assert_eq!(ended, Ended::Done, "{source}\nprinted: {}", f.shown);
    f.shown
}

/// The line and the text of the error.
pub fn wrong(source: &str) -> (u32, String) {
    let mut f = Fake::new();
    match play(source, &["test.bas"], &mut f) {
        Ended::Failed(p) => (p.line, p.text),
        other => panic!("{other:?} instead of an error:\n{source}\nprinted: {}", f.shown),
    }
}
