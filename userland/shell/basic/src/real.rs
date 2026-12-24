//! What a script asks for, done by the system.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, BufWriter, ErrorKind, Read, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use basiclang::{Mode, Now, Stream, System};

/// Output that does not go to a terminal is written in parts of this size.
const PART: usize = 32 << 10;
/// The longest wait before a look whether the script should end, in milliseconds.
const NAP: u64 = 50;

/// Ctrl+C was pressed.
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_interrupt(_: u32) {
    INTERRUPTED.store(true, Relaxed);
}

pub fn forget_interrupt() {
    INTERRUPTED.store(false, Relaxed);
}

/// What went wrong, for people.
pub fn why(e: &io::Error) -> String {
    match e.kind() {
        ErrorKind::NotFound => "it is not there",
        ErrorKind::PermissionDenied => "that is not allowed",
        ErrorKind::AlreadyExists => "it is there already",
        ErrorKind::IsADirectory => "it is a folder",
        ErrorKind::NotADirectory => "a part of the path is not a folder",
        ErrorKind::DirectoryNotEmpty => "the folder is not empty",
        ErrorKind::StorageFull => "the disk is full",
        ErrorKind::ReadOnlyFilesystem => "nothing can be written there",
        ErrorKind::InvalidData => "it is not a text (UTF-8)",
        _ => return e.to_string(),
    }
    .into()
}

pub struct Real {
    /// The title of windows that do not get one.
    name: String,
    out: Vec<u8>,
    is_terminal: bool,
    vars: BTreeMap<String, String>,
    /// Whoever read the output has gone.
    pub reader_left: bool,
}

struct Reading(BufReader<File>);
struct Writing(BufWriter<File>);

impl Stream for Reading {
    fn line(&mut self, limit: usize) -> Result<Option<String>, String> {
        line_of(&mut self.0, limit)
    }

    fn write(&mut self, _: &str) -> Result<(), String> {
        Err("it is open for reading".into())
    }

    fn finish(&mut self) -> Result<(), String> {
        Ok(())
    }
}

impl Stream for Writing {
    fn line(&mut self, _: usize) -> Result<Option<String>, String> {
        Err("it is open for writing".into())
    }

    fn write(&mut self, text: &str) -> Result<(), String> {
        self.0.write_all(text.as_bytes()).map_err(|e| why(&e))
    }

    fn finish(&mut self) -> Result<(), String> {
        self.0.flush().map_err(|e| why(&e))
    }
}

/// A line without its end.
fn line_of(from: &mut impl BufRead, limit: usize) -> Result<Option<String>, String> {
    let mut line = Vec::new();
    let n = from.take(limit as u64 + 2).read_until(b'\n', &mut line).map_err(|e| why(&e))?;
    if n == 0 {
        return Ok(None);
    }
    finish_line(line, limit).map(Some)
}

fn finish_line(mut line: Vec<u8>, limit: usize) -> Result<String, String> {
    if line.last() == Some(&b'\n') {
        line.pop();
        if line.last() == Some(&b'\r') {
            line.pop();
        }
    }
    if line.len() > limit {
        return Err("a line is too long".into());
    }
    String::from_utf8(line).map_err(|_| "it is not a text (UTF-8)".into())
}

impl Real {
    pub fn new(name: &str) -> Self {
        _ = rt::signal::handle(abi::sig::INT, on_interrupt);
        Self { name: name.into(), out: Vec::new(), is_terminal: rt::pty::is_terminal(1), vars: BTreeMap::new(), reader_left: false }
    }

    pub fn flush(&mut self) -> Result<(), String> {
        let done = io::stdout().write_all(&self.out).and_then(|()| io::stdout().flush());
        self.out.clear();
        done.map_err(|e| {
            self.reader_left |= e.kind() == ErrorKind::BrokenPipe;
            format!("cannot print: {}", why(&e))
        })
    }

    /// Runs a program until it ends, with the keyboard and Ctrl+C for it.
    fn child(&mut self, mut c: Command, keep: Option<usize>) -> Result<(i32, String), io::Error> {
        self.flush().map_err(io::Error::other)?;
        c.envs(&self.vars).current_dir(std::env::current_dir()?);
        if keep.is_some() {
            c.stdout(Stdio::piped());
        }
        let own = rt::proc::getpid();
        let front = rt::pty::foreground(0) == Ok(own);
        let mut child = c.spawn()?;
        if front {
            _ = rt::pty::set_foreground(0, child.id());
        }
        let mut bytes = Vec::new();
        let mut read = Ok(0);
        if let (Some(limit), Some(out)) = (keep, child.stdout.take()) {
            read = out.take(limit as u64 + 1).read_to_end(&mut bytes);
            if bytes.len() > limit {
                _ = child.kill();
                read = Err(io::Error::other("it wrote more than a text can hold"));
            }
        }
        let status = child.wait();
        // A shell gives the keyboard to its programs, and nobody else gives it back.
        if front {
            _ = rt::pty::set_foreground(0, own);
        }
        read?;
        let status = match status?.code().unwrap_or(-1) {
            c if c <= -100 => 128 + abi::sig::for_fault(-(c + 100)).unwrap_or(abi::sig::ABRT) as i32,
            c if c < 0 => 128 - c,
            c => c,
        };
        if status == 128 + abi::sig::INT as i32 {
            INTERRUPTED.store(true, Relaxed);
        }
        Ok((status, String::from_utf8_lossy(&bytes).into_owned()))
    }

    /// Shows a window of this program in a process of its own. `None` without a desktop.
    fn dialog(&mut self, kind: &str, text: &str, title: &str, usual: &str) -> Option<(i32, String)> {
        let title = if title.is_empty() { self.name.clone() } else { title.into() };
        let short = |t: &str| t.chars().filter(|c| *c != '\0').take(crate::dialog::MOST).collect::<String>();
        let mut c = Command::new("/sys/apps/basic");
        c.args([crate::dialog::OPTION, kind, &short(&title), &short(text), &short(usual)]);
        self.child(c, Some(64 << 10)).ok().filter(|r| r.0 != crate::dialog::NO_WINDOW)
    }

    fn typed_answer(&mut self, question: &str) -> Result<Option<String>, String> {
        self.print(question)?;
        self.read_line(crate::dialog::MOST)
    }
}

impl System for Real {
    fn stopped(&mut self) -> bool {
        self.reader_left || INTERRUPTED.load(Relaxed)
    }

    fn print(&mut self, text: &str) -> Result<(), String> {
        self.out.extend_from_slice(text.as_bytes());
        if self.is_terminal || self.out.len() > PART { self.flush() } else { Ok(()) }
    }

    fn is_terminal(&mut self) -> bool {
        self.is_terminal
    }

    fn read_line(&mut self, limit: usize) -> Result<Option<String>, String> {
        self.flush()?;
        let mut input = io::stdin().lock();
        let mut line = Vec::new();
        // Not `read_until`: that would go on after Ctrl+C.
        loop {
            let part = match input.fill_buf() {
                Ok(p) => p,
                Err(e) if e.kind() == ErrorKind::Interrupted => {
                    if INTERRUPTED.load(Relaxed) {
                        return Ok(None);
                    }
                    continue;
                }
                Err(e) => return Err(why(&e)),
            };
            if part.is_empty() {
                return if line.is_empty() { Ok(None) } else { finish_line(line, limit).map(Some) };
            }
            let end = part.iter().position(|&b| b == b'\n');
            let n = end.map_or(part.len(), |i| i + 1);
            if line.len() <= limit + 2 {
                line.extend_from_slice(&part[..n]);
            }
            input.consume(n);
            if end.is_some() {
                return finish_line(line, limit).map(Some);
            }
        }
    }

    fn env(&mut self, name: &str) -> Option<String> {
        self.vars.get(name).cloned().or_else(|| std::env::vars_os().find(|v| v.0 == name).map(|v| v.1.to_string_lossy().into_owned()))
    }

    fn set_env(&mut self, name: &str, value: &str) -> Result<(), String> {
        if name.is_empty() || name.contains(['=', '\0']) || value.contains('\0') {
            return Err("a variable cannot be called that".into());
        }
        self.vars.insert(name.into(), value.into());
        Ok(())
    }

    fn now(&mut self) -> Now {
        let (year, month, day, hour, minute, second) = rt::time::civil(rt::time::local_secs());
        Now { year, month, day, hour, minute, second, milli: (rt::time::now_ms() % 1000) as u32 }
    }

    fn sleep(&mut self, seconds: f64) {
        _ = self.flush();
        let end = rt::time::uptime_ms().saturating_add((seconds * 1000.0) as u64);
        while !self.stopped() {
            match end.saturating_sub(rt::time::uptime_ms()) {
                0 => break,
                left => rt::time::sleep_ms(left.min(NAP)),
            }
        }
    }

    fn random(&mut self) -> u64 {
        let mut b = [0; 8];
        rt::random_fill(&mut b);
        u64::from_le_bytes(b)
    }

    fn open(&mut self, path: &str, mode: Mode) -> Result<Box<dyn Stream>, String> {
        if fs::metadata(path).is_ok_and(|m| m.is_dir()) {
            return Err("it is a folder".into());
        }
        let file = match mode {
            Mode::Input => File::open(path),
            Mode::Output => File::create(path),
            Mode::Append => OpenOptions::new().append(true).create(true).open(path),
        }
        .map_err(|e| why(&e))?;
        Ok(if mode == Mode::Input { Box::new(Reading(BufReader::new(file))) } else { Box::new(Writing(BufWriter::new(file))) })
    }

    fn read_file(&mut self, path: &str, limit: usize) -> Result<String, String> {
        let mut bytes = Vec::new();
        File::open(path).and_then(|f| f.take(limit as u64 + 1).read_to_end(&mut bytes)).map_err(|e| why(&e))?;
        if bytes.len() > limit {
            return Err(format!("it is too large for a text (more than {} MB)", limit >> 20));
        }
        String::from_utf8(bytes).map_err(|_| "it is not a text (UTF-8)".into())
    }

    fn write_file(&mut self, path: &str, text: &str, append: bool) -> Result<(), String> {
        let mut s = self.open(path, if append { Mode::Append } else { Mode::Output })?;
        s.write(text)?;
        s.finish()
    }

    fn look(&mut self, path: &str) -> Option<(bool, u64)> {
        fs::metadata(path).ok().map(|m| (m.is_dir(), m.len()))
    }

    fn list(&mut self, folder: &str) -> Result<Vec<String>, String> {
        let all = fs::read_dir(folder).map_err(|e| why(&e))?;
        Ok(all.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
    }

    fn copy(&mut self, from: &str, to: &str) -> Result<(), String> {
        // Copying a file onto itself would leave nothing of it.
        if let (Ok(a), Ok(b)) = (fs::canonicalize(from), fs::canonicalize(to))
            && a == b
        {
            return Err("it is the same file".into());
        }
        fs::copy(from, to).map(|_| ()).map_err(|e| why(&e))
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        match fs::rename(from, to) {
            // Another disk.
            Err(e) if e.kind() == ErrorKind::CrossesDevices && fs::metadata(from).is_ok_and(|m| m.is_file()) => {
                fs::copy(from, to).and_then(|_| fs::remove_file(from)).map_err(|e| why(&e))
            }
            Err(e) if e.kind() == ErrorKind::CrossesDevices => Err("a folder cannot go to another disk".into()),
            r => r.map_err(|e| why(&e)),
        }
    }

    fn delete(&mut self, path: &str) -> Result<(), String> {
        fs::remove_file(path).map_err(|e| why(&e))
    }

    fn mkdir(&mut self, path: &str) -> Result<(), String> {
        fs::create_dir(path).map_err(|e| why(&e))
    }

    fn rmdir(&mut self, path: &str) -> Result<(), String> {
        fs::remove_dir(path).map_err(|e| why(&e))
    }

    fn chdir(&mut self, path: &str) -> Result<(), String> {
        std::env::set_current_dir(path).map_err(|e| why(&e))
    }

    fn curdir(&mut self) -> String {
        std::env::current_dir().map_or_else(|_| "/".into(), |d| d.to_string_lossy().into_owned())
    }

    fn shell(&mut self, line: &str, keep: Option<usize>) -> Result<(i32, String), String> {
        let mut c = Command::new("/sys/apps/sh");
        c.args(["-c", line]);
        self.child(c, keep).map_err(|e| format!("the shell: {}", why(&e)))
    }

    fn run(&mut self, words: &[String], keep: Option<usize>) -> Result<(i32, String), String> {
        let Some((name, rest)) = words.split_first() else { return Err("a program is missing".into()) };
        let mut c = match crate::script(name, &self.curdir()) {
            Some(path) => {
                let mut c = Command::new("/sys/apps/basic");
                c.args(["--start", &path]);
                c
            }
            None => Command::new(name),
        };
        c.args(rest);
        self.child(c, keep).map_err(|e| match e.kind() {
            ErrorKind::NotFound => format!("{name}: there is no such program"),
            _ => format!("{name}: {}", why(&e)),
        })
    }

    fn http_get(&mut self, url: &str, limit: usize) -> Result<String, String> {
        self.flush()?;
        let url = if url.contains("://") { url.to_owned() } else { format!("http://{url}") };
        let r = rt::http::get(&url).map_err(|e| e.to_string())?;
        if !(200..300).contains(&r.status) {
            return Err(format!("the server answered {}", r.status));
        }
        let text = rt::http::charset::text(&r.body, r.header("content-type"));
        if text.len() > limit { Err("it is too large for a text".into()) } else { Ok(text) }
    }

    fn notify(&mut self, title: &str, text: &str) -> Result<(), String> {
        rt::win::notify(title, text, "").map(|_| ()).map_err(|e| match e {
            e if e == -abi::err::EAGAIN => "too many notifications in a minute".into(),
            e => format!("no notification: {}", abi::err::name(e)),
        })
    }

    fn message(&mut self, text: &str, title: &str) -> Result<(), String> {
        if self.dialog("message", text, title, "").is_none() {
            self.typed_answer(&format!("{text}\n(Enter) "))?;
        }
        Ok(())
    }

    fn ask(&mut self, text: &str, title: &str) -> Result<bool, String> {
        if let Some((code, _)) = self.dialog("ask", text, title, "") {
            return Ok(code == 0);
        }
        let answer = self.typed_answer(&format!("{text} (y/N) "))?;
        Ok(answer.is_some_and(|a| ["y", "yes"].contains(&a.trim().to_lowercase().as_str())))
    }

    fn ask_text(&mut self, text: &str, title: &str, usual: &str) -> Result<Option<String>, String> {
        if let Some((code, answer)) = self.dialog("text", text, title, usual) {
            return Ok((code == 0).then_some(answer));
        }
        let hint = if usual.is_empty() { String::new() } else { format!(" [{usual}]") };
        let answer = self.typed_answer(&format!("{text}{hint} "))?;
        Ok(answer.map(|a| if a.is_empty() { usual.into() } else { a }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_end_in_both_ways() {
        let mut r = BufReader::new("ab\r\n\nก\nlast".as_bytes());
        let mut next = || line_of(&mut r, 5).unwrap();
        assert_eq!([next(), next(), next(), next(), next()], [Some("ab".into()), Some(String::new()), Some("ก".into()), Some("last".into()), None]);
        assert!(line_of(&mut "123456\n".as_bytes(), 5).is_err());
        assert!(line_of(&mut "12345\n".as_bytes(), 5).is_ok());
        assert!(line_of(&mut &b"\xff\n"[..], 5).is_err());
    }
}
