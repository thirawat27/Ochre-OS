//! What the runtime of QBNex asks of a system, done by Ochre: the terminal, the shell, the
//! clipboard, sound and HTTP. The windows are in `screen.rs` and `panel.rs`.

use std::cell::Cell;
use std::io::{self, Read, Write};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::mpsc;
use std::time::Duration;

use qb_ext::http::Response;
use qb_runtime::embed::System;
use qb_runtime::shell::Mode;
use rt::http::{Client, Method, Request};

/// Connects the runtime with the system. Before a program runs, once.
pub fn install() {
    qb_runtime::embed::install(System {
        window: crate::screen::host,
        clip_get: || rt::win::clip_get().into_bytes(),
        clip_set: |t| rt::win::clip_set(&String::from_utf8_lossy(t)),
        is_terminal: rt::pty::is_terminal,
        key_mode,
        typed,
        shell,
        free_space: |p| rt::fs::space(&p.to_string_lossy()).map_or(0, |s| s.free as i64),
    });
    qb_audio::device::set_output(sound);
    qb_ext::http::set_client(http);
    qb_exec::set_symbols(crate::native::find);
}

/// The program that compiles has no business with any of it.
pub fn install_for_compiler() {
    qb_runtime::embed::install(System {
        window: || None,
        clip_get: Vec::new,
        clip_set: |_| {},
        is_terminal: |_| false,
        key_mode: |_| false,
        typed: |_| None,
        // Only `chmod` for what it wrote.
        shell: |_, _| 0,
        free_space: |_| 0,
    });
}

// ---- the terminal -----------------------------------------------------------------------------

/// The mode of the terminal before a program took its keys one by one.
static LINES: Mutex<Option<usize>> = Mutex::new(None);

fn key_mode(on: bool) -> bool {
    let mut lines = LINES.lock().unwrap_or_else(|e| e.into_inner());
    if !on {
        if let Some(m) = lines.take() {
            _ = rt::pty::set_mode(0, m);
        }
        return true;
    }
    if lines.is_some() {
        return true;
    }
    let Ok(m) = rt::pty::mode(0) else { return false };
    // Ctrl+C still stops the program.
    if rt::pty::set_mode(0, m & !(rt::pty::ICANON | rt::pty::ECHO)).is_err() {
        return false;
    }
    *lines = Some(m);
    true
}

fn typed(wait: Option<u64>) -> Option<Vec<u8>> {
    let mut fds = [abi::PollFd { fd: 0, events: abi::poll::IN, revents: 0 }];
    match rt::fs::poll(&mut fds, wait) {
        Ok(0) => return Some(Vec::new()),
        Err(e) if e == -abi::err::EINTR => return Some(Vec::new()),
        Err(_) => return None,
        Ok(_) => {}
    }
    let mut part = [0; 256];
    match rt::fs::read_fd(0, &mut part) {
        Ok(0) => None,
        Ok(n) => Some(part[..n].to_vec()),
        Err(e) if e == -abi::err::EINTR => Some(Vec::new()),
        Err(_) => None,
    }
}

// ---- other programs -----------------------------------------------------------------------------

/// The result of a program as a shell gives it.
pub fn status_code(code: Option<i32>) -> i32 {
    match code.unwrap_or(-1) {
        c if c <= -100 => 128 + abi::sig::for_fault(-(c + 100)).unwrap_or(abi::sig::ABRT) as i32,
        c if c < 0 => 128 - c,
        c => c,
    }
}

/// Runs a program until it ends, with the keyboard and Ctrl+C for it. With `keep`: at most so much
/// of what it writes comes back.
pub fn child(c: Command, keep: Option<usize>) -> io::Result<(i32, Vec<u8>)> {
    child_of(c, keep, true)
}

/// The same. `ends`: Ctrl+C while it runs ends this program, too.
pub fn child_of(mut c: Command, keep: Option<usize>, ends: bool) -> io::Result<(i32, Vec<u8>)> {
    qb_runtime::console::keys::key_mode_off();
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
    let status = status_code(status?.code());
    if front && ends && status == 128 + abi::sig::INT as i32 {
        // It was meant for all that runs here.
        std::process::exit(status);
    }
    Ok((status, bytes))
}

fn shell(line: Option<&[u8]>, mode: Mode) -> i64 {
    let mut c = Command::new("/sys/apps/sh");
    if let Some(l) = line {
        c.args(["-c", &String::from_utf8_lossy(l)]);
    }
    if !mode.show {
        c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    }
    if mode.wait {
        return child(c, None).map_or(-1, |r| i64::from(r.0));
    }
    start(c).map_or(-1, |()| 0)
}

/// Starts a program that nobody waits for.
pub fn start(mut c: Command) -> io::Result<()> {
    let mut child = c.spawn()?;
    _ = std::thread::Builder::new().stack_size(64 << 10).spawn(move || child.wait());
    Ok(())
}

// ---- sound --------------------------------------------------------------------------------------

const RATE: u32 = 48_000;

type Sound = (u32, Box<dyn FnMut(&[f32]) -> bool>);

fn sound() -> Option<Sound> {
    let stream = rt::audio::Stream::open(RATE, 2).ok()?;
    let mut samples: Vec<i16> = Vec::new();
    Some((
        RATE,
        Box::new(move |mix| {
            samples.clear();
            samples.extend(mix.iter().map(|s| (s.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16));
            stream.write_all(&samples).is_ok()
        }),
    ))
}

// ---- HTTP ---------------------------------------------------------------------------------------

/// The lines `Name: value` of a program, or of an answer (which begins with its status).
fn header_lines(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.split('\n').filter_map(|l| l.trim_end_matches('\r').split_once(':')).map(|(n, v)| (n.trim(), v.trim()))
}

fn http(method: &str, url: &str, headers: &str, body: &[u8], wait: Duration, limit: u64) -> Result<Response, String> {
    let all = [Method::Get, Method::Head, Method::Post, Method::Put, Method::Patch, Method::Delete, Method::Options];
    let method = all.into_iter().find(|m| m.as_str().eq_ignore_ascii_case(method)).ok_or_else(|| format!("{method}: there is no such method"))?;
    let mut request = Request { method, body: body.to_vec(), limit: usize::try_from(limit).unwrap_or(usize::MAX), ..Request::get(url) };
    request.headers = header_lines(headers).map(|(n, v)| (n.into(), v.into())).collect();
    request.cache = rt::http::CacheMode::Off;
    // The client has longer limits of its own.
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new().stack_size(1 << 20).spawn(move || tx.send(Client::new().send(&request))).map_err(|e| e.to_string())?;
    let r = rx.recv_timeout(wait).map_err(|_| "timeout: the server did not answer in time")?.map_err(|e| e.to_string())?;
    Ok(Response { status: r.status as u16, headers: headers_of(&r.head).into_bytes(), body: r.body })
}

/// The headers of an answer, as QBNex looks for them: the names in small letters.
fn headers_of(head: &str) -> String {
    header_lines(head).map(|(n, v)| format!("{}: {v}", n.to_ascii_lowercase())).collect::<Vec<_>>().join("\r\n")
}

// ---- output -------------------------------------------------------------------------------------

/// Standard output. A program whose reader has gone (`list.bas | head`) ends there.
pub struct Output(Cell<bool>);

impl Output {
    pub fn new() -> Self {
        Self(Cell::new(false))
    }
}

impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match io::stdout().write(bytes) {
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => std::process::exit(128 + abi::sig::PIPE as i32),
            Err(e) => {
                if !self.0.replace(true) {
                    eprintln!("basic: cannot print: {}", crate::why(&e));
                }
                Err(e)
            }
            n => n,
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        io::stdout().flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_are_those_of_a_shell() {
        assert_eq!([status_code(Some(0)), status_code(Some(3)), status_code(Some(-2)), status_code(None)], [0, 3, 130, 129]);
    }

    #[test]
    fn headers_come_as_lines() {
        let head = "HTTP/1.1 200 OK\r\nContent-Type: a/b\r\nDate: 10:20\r\n\r\n";
        assert_eq!(header_lines(head).collect::<Vec<_>>(), [("Content-Type", "a/b"), ("Date", "10:20")]);
        assert_eq!(header_lines("A: 1\nB:2").count(), 2);
        assert_eq!(headers_of(head), "content-type: a/b\r\ndate: 10:20");
    }
}
