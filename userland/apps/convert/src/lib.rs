//! Text Converter: writes a text in another way and back, numbers in other bases, Unix time as a
//! date, and check sums of texts and files. What stands together in a page is always the same thing,
//! so whichever field is written in, the others follow.

mod code;
mod sums;
mod values;

use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};

use alovira::prelude::*;
use alovira::{Command, FileDialog, files, icons, kit, waker};

use code::{Code, Wrong};
use sums::Sums;
use values::BASES;

/// As much as a field stays quick with.
const MOST: usize = 100_000;

fn log(s: &str) {
    rt::log(&format!("convert: {s}"));
}

/// What a field shows as its mistake.
fn told(w: Wrong) -> String {
    if w.at == 0 { tr(w.what).to_owned() } else { format!("{}: {} {}", tr(w.what), tr("letter"), w.at) }
}

/// A field with its name and a button to copy it above it. Returns whether the user changed it.
fn field(ui: &mut Ui, name: &str, hint: &str, text: &mut String, rows: usize, wrong: &str, read_only: bool) -> bool {
    let width = ui.available_width();
    let id = ui.id().with(("field", name));
    let head = ui.allocate(vec2(width, 0.8 * ui.ctx.theme.control_height));
    ui.at(id, head, |ui| {
        ui.row(|ui| {
            // The name stands in the middle of the height that the button needs.
            ui.reserve(vec2(0.0, head.height()));
            ui.label(name);
            ui.row_right(|ui| {
                if ui.enabled(!text.is_empty(), |ui| {
                    ui.add(Button::icon_only(icons::COPY).clear().small()).tooltip(ui, &format!("{}: {name}", tr("Copy"))).clicked
                }) {
                    ui.ctx.command(Command::Copy(text.clone()));
                    ui.toast(tr("Copied to the clipboard"));
                }
            });
        });
    });
    let mut f = TextField::new(hint, text).name(name).rows(rows).width(width).max_length(MOST).error(wrong);
    if read_only {
        f = f.read_only();
    }
    ui.add(f).changed
}

// ---- texts ----

const CODES: [(&str, Code); 4] = [("Base64", Code::Base64), ("Hex", Code::Hex), ("URL", Code::Url), ("HTML", Code::Html)];

#[derive(Default)]
struct Texts {
    code: usize,
    plain: String,
    coded: String,
    /// What is wrong with the coded text.
    wrong: Option<Wrong>,
}

impl Texts {
    fn write(&mut self) {
        (self.coded, self.wrong) = (CODES[self.code].1.write(self.plain.as_bytes()), None);
    }

    fn read(&mut self) {
        let read = CODES[self.code].1.read(&self.coded);
        let text = read.and_then(|b| String::from_utf8(b).map_err(|_| Wrong { what: "This is readable, but what it holds is no text", at: 0 }));
        match text {
            Ok(t) => (self.plain, self.wrong) = (t, None),
            Err(w) => (self.plain, self.wrong) = (String::new(), Some(w)),
        }
    }

    fn show(&mut self, ui: &mut Ui) {
        let mut code = self.code;
        ui.add(Segmented::new(&mut code, &CODES.map(|c| c.0)).width(ui.available_width().min(420.0)));
        if code != self.code {
            self.code = code;
            // A text that could not be read may be right for the other way.
            if self.wrong.is_some() { self.read() } else { self.write() }
        }
        if field(ui, tr("Text"), tr("Type or paste a text"), &mut self.plain, 6, "", false) {
            self.write();
        }
        let wrong = self.wrong.map(told).unwrap_or_default();
        if field(ui, CODES[self.code].0, tr("Or what is to be read"), &mut self.coded, 6, &wrong, false) {
            self.read();
        }
    }
}

// ---- numbers ----

#[derive(Default)]
struct Numbers {
    texts: [String; 4],
    /// The field that is not a number.
    wrong: Option<usize>,
}

impl Numbers {
    fn read(&mut self, from: usize) {
        let empty = self.texts[from].trim().is_empty();
        let n = values::number(&self.texts[from], BASES[from].0);
        self.wrong = (n.is_none() && !empty).then_some(from);
        for (i, t) in self.texts.iter_mut().enumerate().filter(|(i, _)| *i != from) {
            *t = n.map(|n| values::digits(n, BASES[i].0)).unwrap_or_default();
        }
    }

    fn show(&mut self, ui: &mut Ui) {
        for i in 0..BASES.len() {
            let wrong = if self.wrong == Some(i) { tr("This is no whole number of this kind, or it is too large") } else { "" };
            if field(ui, tr(BASES[i].1), "0", &mut self.texts[i], 1, wrong, false) {
                self.read(i);
            }
        }
    }
}

// ---- time ----

#[derive(Default)]
struct Times {
    /// Seconds since 1970, and the date here and in UTC.
    texts: [String; 3],
    wrong: Option<usize>,
    at: Option<u64>,
}

/// Seconds that the clock here is ahead of UTC.
fn ahead() -> i64 {
    rt::config_get(abi::config::TZ_OFFSET) * 60
}

impl Times {
    fn set(&mut self, at: Option<u64>, except: Option<usize>, ahead: i64) {
        self.at = at;
        let texts = at.map(|s| [s.to_string(), values::written(s.saturating_add_signed(ahead)), values::written(s)]).unwrap_or_default();
        for (i, t) in texts.into_iter().enumerate().filter(|(i, _)| Some(*i) != except) {
            self.texts[i] = t;
        }
    }

    fn read(&mut self, from: usize, ahead: i64) {
        let text = &self.texts[from];
        let at = match from {
            0 => values::seconds(text).map(|s| s.0),
            1 => values::date(text).and_then(|s| s.checked_add_signed(-ahead)),
            _ => values::date(text),
        };
        self.wrong = (at.is_none() && !text.trim().is_empty()).then_some(from);
        self.set(at, Some(from), ahead);
    }

    fn show(&mut self, ui: &mut Ui) {
        const HINT: &str = "2026-12-24 07:30:00";
        let names = [tr("Seconds since 1970"), tr("Date and time here"), tr("Date and time in UTC")];
        for (i, name) in names.into_iter().enumerate() {
            let wrong = match i {
                _ if self.wrong != Some(i) => "",
                0 => tr("This has to be a number of seconds or milliseconds"),
                _ => tr("Write it as year-month-day hours:minutes:seconds, with the year of the Common Era from 1970"),
            };
            if field(ui, name, if i == 0 { "0" } else { HINT }, &mut self.texts[i], 1, wrong, false) {
                self.read(i, ahead());
            }
        }
        ui.row(|ui| {
            if ui.add(Button::new(tr("Now")).icon(icons::CLOCK)).clicked {
                self.wrong = None;
                self.set(Some(rt::time::now_ms() / 1000), None, ahead());
            }
        });
        let Some(at) = self.at else { return };
        let here = at.saturating_add_signed(ahead());
        let (y, m, d, h, min, s) = rt::time::civil(here);
        const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
        // The first day of 1970 was a Thursday.
        let day = tr(DAYS[(here / 86400 + 3) as usize % 7]);
        let names = &ui.ctx.theme.words.calendar;
        let text = format!("{day} {d} {} {}, {h:02}:{min:02}:{s:02}", names.months[m as usize - 1], y + names.year_offset);
        ui.secondary(text);
        if values::seconds(&self.texts[0]).is_some_and(|s| s.1) {
            ui.secondary(tr("The number was read as milliseconds."));
        }
    }
}

// ---- check sums ----

/// A file that is being read by a thread.
struct Reading {
    path: String,
    size: u64,
    done: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    end: Receiver<Result<[String; 3], String>>,
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct Checks {
    text: String,
    /// The name of the file whose sums these are, or nothing for the text.
    file: Option<String>,
    sums: [String; 3],
    other: String,
    reading: Option<Reading>,
    trouble: Option<String>,
}

/// The sums of a file, or nothing when it is not wanted any more.
fn sums_of(path: &str, done: &AtomicU64, stop: &AtomicBool) -> std::io::Result<Option<[String; 3]>> {
    let mut file = std::fs::File::open(path)?;
    let (mut sums, mut piece) = (Sums::new(), vec![0; 1 << 18]);
    while !stop.load(Ordering::Relaxed) {
        let n = file.read(&mut piece)?;
        if n == 0 {
            return Ok(Some(sums.finish()));
        }
        sums.update(&piece[..n]);
        done.fetch_add(n as u64, Ordering::Relaxed);
    }
    Ok(None)
}

/// Which of the sums somebody else's is, with spaces and large letters or without.
fn same(sums: &[String; 3], other: &str) -> Option<usize> {
    let other = other.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    sums.iter().position(|s| !s.is_empty() && *s == other)
}

impl Checks {
    fn of_text(&mut self) {
        let mut s = Sums::new();
        s.update(self.text.as_bytes());
        (self.sums, self.file, self.reading, self.trouble) = (s.finish(), None, None, None);
    }

    fn open(&mut self, path: String) {
        let (send, end) = channel();
        let (done, stop) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)));
        let size = std::fs::metadata(&path).map_or(0, |m| m.len());
        let (p, d, s, wake) = (path.clone(), done.clone(), stop.clone(), waker());
        std::thread::spawn(move || {
            if let Some(r) = sums_of(&p, &d, &s).map_err(|e| e.to_string()).transpose() {
                _ = send.send(r);
                wake.wake();
            }
        });
        self.trouble = None;
        self.reading = Some(Reading { path, size, done, stop, end });
    }

    fn hear(&mut self) {
        let Some((r, end)) = self.reading.as_ref().and_then(|r| Some((r, r.end.try_recv().ok()?))) else { return };
        let name = r.path.rsplit('/').next().unwrap_or(&r.path).to_owned();
        match end {
            Ok(sums) => {
                log(&format!("{name}: {}", sums[2]));
                (self.sums, self.file) = (sums, Some(name));
                self.text.clear();
            }
            Err(e) => {
                log(&format!("cannot read {}: {e}", r.path));
                self.trouble = Some(format!("{name}: {e}"));
            }
        }
        self.reading = None;
    }

    fn show(&mut self, ui: &mut Ui) {
        let width = ui.available_width();
        let hint = if self.file.is_some() { tr("Type a text to see its sums instead") } else { tr("Type or paste a text") };
        if field(ui, tr("Text"), hint, &mut self.text, 3, "", false) {
            self.of_text();
        }
        let mut stopped = false;
        if let Some(r) = &self.reading {
            let done = r.done.load(Ordering::Relaxed);
            ui.secondary(format!("{} {}: {} / {}", tr("Reading"), r.path, files::size(done), files::size(r.size)));
            ui.row(|ui| {
                let button = 110.0;
                ui.add(Progress::new(tr("Reading"), if r.size == 0 { 0.0 } else { (done as f32 / r.size as f32).min(1.0) }).width(width - button));
                stopped = ui.add(Button::new(tr("Stop")).small()).clicked;
            });
            ui.ctx.request_repaint_after(std::time::Duration::from_millis(100));
        } else {
            ui.row(|ui| {
                if ui.add(Button::new(tr("Choose a file…")).icon(icons::FOLDER_OPEN)).clicked {
                    ui.ctx.choose_files(FileDialog::open("sums").title(tr("Choose a file")).starts_in("/home"));
                }
                if let Some(name) = &self.file {
                    ui.secondary(name.as_str());
                }
            });
        }
        if stopped {
            self.reading = None;
        }
        if let Some(t) = &self.trouble {
            Banner::error(tr("The file cannot be read")).text(t.as_str()).show(ui);
        }
        for (name, sum) in sums::NAMES.into_iter().zip(&mut self.sums) {
            field(ui, name, "", sum, 1, "", true);
        }
        let found = same(&self.sums, &self.other);
        let wrong = if self.other.trim().is_empty() || found.is_some() { "" } else { tr("This is none of the sums above") };
        field(ui, tr("Compare with"), tr("Paste the sum that it should have"), &mut self.other, 1, wrong, false);
        if let Some(i) = found {
            Banner::success(format!("{} ({})", tr("The sums are the same"), sums::NAMES[i])).show(ui);
        }
    }
}

// ---- the window ----

struct Converter {
    page: usize,
    texts: Texts,
    numbers: Numbers,
    times: Times,
    checks: Checks,
}

impl Converter {
    fn new() -> Self {
        let mut c = Self { page: 0, texts: Texts::default(), numbers: Numbers::default(), times: Times::default(), checks: Checks::default() };
        c.times.set(Some(rt::time::now_ms() / 1000), None, ahead());
        c.checks.of_text();
        c
    }
}

fn pages() -> [(Icon, &'static str); 4] {
    [(icons::CODE, tr("Texts")), (icons::HASH, tr("Numbers")), (icons::CLOCK, tr("Unix time")), (icons::SHIELD_CHECK, tr("Check sums"))]
}

impl Program for Converter {
    fn header(&mut self, ui: &mut Ui) {
        kit::sections_menu(ui, &mut self.page, &pages());
    }

    fn ui(&mut self, ui: &mut Ui) {
        let shown = self.page;
        self.checks.hear();
        if let Some(p) = ui.ctx.chosen_files("sums").and_then(|p| p.into_iter().next()) {
            self.checks.open(p.to_string_lossy().into_owned());
        }
        for (i, key) in ['1', '2', '3', '4'].into_iter().enumerate() {
            if ui.ctx.input.take_shortcut(key) {
                self.page = i;
            }
        }
        let rows = pages();
        let mut page = self.page;
        kit::sections(ui, &mut page, &rows, |ui, page| {
            kit::page(ui, rows[page].1, rows[page].1, |ui| {
                ui.spacing = 8.0;
                match page {
                    0 => self.texts.show(ui),
                    1 => self.numbers.show(ui),
                    2 => self.times.show(ui),
                    _ => self.checks.show(ui),
                }
            })
        });
        if page != shown {
            // The header above was drawn before.
            ui.ctx.request_repaint();
        }
        self.page = page;
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let mut c = Converter::new();
    // A file is given to see its sums.
    if let Some(path) = rt::args().into_iter().next() {
        c.page = 3;
        c.checks.open(path);
    }
    App::new("Text Converter").size(760.0, 600.0).run_program(c);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_texts_follow_each_other() {
        let mut t = Texts { plain: "สวัสดี & <b>".into(), ..Texts::default() };
        for code in 0..CODES.len() {
            t.code = code;
            t.write();
            t.plain.clear();
            t.read();
            assert_eq!((t.plain.as_str(), t.wrong), ("สวัสดี & <b>", None));
        }
        (t.code, t.coded) = (1, "ff".into());
        t.read();
        assert!(t.wrong.is_some() && t.plain.is_empty(), "these bytes are no text");
    }

    #[test]
    fn numbers_follow_each_other() {
        let mut n = Numbers::default();
        n.texts[1] = "ff".into();
        n.read(1);
        assert_eq!((n.texts.each_ref().map(String::as_str), n.wrong), (["255", "ff", "1111 1111", "377"], None));
        n.texts[2] = "12".into();
        n.read(2);
        assert_eq!((n.texts.each_ref().map(String::as_str), n.wrong), (["", "", "12", ""], Some(2)));
        n.texts[2].clear();
        n.read(2);
        assert_eq!(n.wrong, None, "an empty field is no mistake");
    }

    #[test]
    fn times_know_the_place() {
        let mut t = Times::default();
        t.texts[1] = "1970-01-01 07:00".into();
        t.read(1, 7 * 3600);
        assert_eq!((t.at, t.texts[0].as_str(), t.texts[2].as_str()), (Some(0), "0", "1970-01-01 00:00:00"));
        t.texts[1] = "1970-01-01 06:59".into();
        t.read(1, 7 * 3600);
        assert_eq!((t.at, t.wrong), (None, Some(1)), "this was before 1970 in UTC");
        t.texts[0] = "253402300799".into();
        t.read(0, 14 * 3600);
        assert_eq!((t.at, t.wrong), (Some(253_402_300), None), "so large a number means milliseconds");
    }

    #[test]
    fn sums_are_compared_as_people_paste_them() {
        let mut c = Checks { text: "abc".into(), ..Checks::default() };
        c.of_text();
        assert_eq!(same(&c.sums, " 900150983CD24FB0D6963F7D28E17F72  abc.txt\n"), Some(0));
        assert_eq!((same(&c.sums, ""), same(&c.sums, "90"), same(&Default::default(), "")), (None, None, None));
    }

    #[test]
    fn files_are_read_to_their_end() {
        let path = std::env::temp_dir().join(format!("ochre-convert-{}", std::process::id()));
        std::fs::write(&path, vec![b'a'; 1_000_000]).unwrap();
        let (done, name) = (AtomicU64::new(0), path.to_str().unwrap());
        let sums = sums_of(name, &done, &AtomicBool::new(false)).unwrap().unwrap();
        let stopped = sums_of(name, &done, &AtomicBool::new(true)).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!((sums[1].as_str(), done.into_inner(), stopped), ("34aa973cd4c4daa4f61eeb2bdbad27316534016f", 1_000_000, None));
        assert!(sums_of(name, &AtomicU64::new(0), &AtomicBool::new(false)).is_err());
    }
}
