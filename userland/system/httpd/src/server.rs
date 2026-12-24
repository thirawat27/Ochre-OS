//! The connections. One thread serves them all and never waits for a single one, so that a slow
//! client costs a place and no more. Places are few: who takes one and does nothing with it loses it
//! after some time, and at once if somebody else needs it.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use abi::{PollFd, err, poll, sig, sock};
use rt::net::{Addr, TcpListener, TcpStream};
use rt::{fs, proc, signal};

use crate::Options;
use crate::answer::{self, Answer, Body};
use crate::request;

/// Connections at once. Together with the places of the listener they take about 25 MiB.
pub const MOST: usize = 200;
/// A request has so long to arrive.
const REQUEST: Duration = Duration::from_secs(10);
/// So long a connection waits for its next request.
const IDLE: Duration = Duration::from_secs(15);
/// A client that takes less than this many bytes in that time is let go.
const SLOWEST: (u64, Duration) = (4096, Duration::from_secs(30));
/// How long a connection is safe from being closed for the sake of another.
const SAFE: Duration = Duration::from_secs(1);
/// A download that has not moved for so long may be closed for the sake of another.
const STUCK: Duration = Duration::from_secs(5);
/// What is under way when the server ends has so long.
const LAST: Duration = Duration::from_secs(3);
const PIECE: usize = 32 * 1024;

static WAKE: AtomicUsize = AtomicUsize::new(0);
static END: AtomicBool = AtomicBool::new(false);

extern "C" fn on_term(_: u32) {
    END.store(true, Ordering::Release);
    let _ = fs::write_fd(WAKE.load(Ordering::Acquire), b"!");
}

/// What is on its way to a client.
struct Sending {
    piece: Vec<u8>,
    sent: usize,
    rest: Option<(File, u64)>,
    keep: bool,
    /// Since when, and how much went since then.
    window: (Instant, u64),
    moved: Instant,
}

struct Connection {
    stream: TcpStream,
    from: String,
    input: Vec<u8>,
    sending: Option<Sending>,
    /// Since when it waits for a request, and until when it may.
    waits: Instant,
    until: Instant,
    /// The client has ended its side, which `POLL` would tell again and again.
    half: bool,
}

fn say(e: isize) -> io::Error {
    io::Error::other(err::name(e))
}

pub fn serve(o: &Options) -> io::Result<()> {
    let root = std::fs::canonicalize(&o.folder)?;
    if !root.is_dir() {
        return Err(io::Error::other("this is not a folder"));
    }
    let (woken, wake) = proc::pipe(abi::pipe::NONBLOCK_READ | abi::pipe::NONBLOCK_WRITE).map_err(say)?;
    WAKE.store(wake, Ordering::Release);
    for s in [sig::TERM, sig::INT] {
        signal::handle(s, on_term).map_err(say)?;
    }
    let listener = TcpListener::listen(o.port, sock::MAX_BACKLOG).map_err(say)?;
    let folder = root.to_str().filter(|r| !r.contains('\n')).ok_or_else(|| io::Error::other("this folder has an odd name"))?;
    proc::sandbox(&format!("r {folder}\n"), abi::sandbox::NETWORK).map_err(say)?;
    let _ = writeln!(io::stdout(), "serves {folder} on port {}", listener.port());

    let mut all: Vec<Connection> = Vec::new();
    let mut rest = Instant::now();
    while !END.load(Ordering::Acquire) {
        let now = Instant::now();
        // No descriptor or no memory for one more: wait a little instead of asking again at once.
        let open = now >= rest && (all.len() < o.most || victim(&all, now).is_some());
        wait(&mut all, Some(woken), open.then(|| listener.fd()), &root, o.list);
        if !open {
            continue;
        }
        loop {
            // Without a place for it a client stays in the queue: once accepted it is owed an answer.
            let gone = if all.len() < o.most { None } else { victim(&all, Instant::now()) };
            if all.len() >= o.most && gone.is_none() {
                break;
            }
            match listener.accept(0) {
                Ok((stream, from)) => {
                    if let Some(i) = gone {
                        all.swap_remove(i);
                    }
                    all.extend(Connection::new(stream, from));
                }
                Err(e) if e == -err::EAGAIN || e == -err::ETIMEDOUT || e == -err::EINTR => break,
                Err(_) => {
                    rest = Instant::now() + Duration::from_millis(100);
                    break;
                }
            }
        }
    }
    drop(listener);
    let end = Instant::now() + LAST;
    all.retain(|c| c.sending.is_some());
    while !all.is_empty() && Instant::now() < end {
        wait(&mut all, None, None, &root, o.list);
        all.retain(|c| c.sending.is_some());
    }
    let _ = writeln!(io::stdout(), "has ended");
    Ok(())
}

/// The connection to give up for a new one: the one that has done nothing for longest.
fn victim(all: &[Connection], now: Instant) -> Option<usize> {
    let idle = |c: &Connection| match &c.sending {
        None => Some(now - c.waits).filter(|t| *t > SAFE),
        Some(s) => Some(now - s.moved).filter(|t| *t > STUCK),
    };
    all.iter().enumerate().filter_map(|(i, c)| Some((idle(c)?, i))).max().map(|(_, i)| i)
}

/// Waits until a connection can go on, and lets it. Also ends the ones that are out of time.
fn wait(all: &mut Vec<Connection>, woken: Option<usize>, listener: Option<usize>, root: &Path, list: bool) {
    let entry = |fd: Option<usize>, events| PollFd { fd: fd.map_or(-1, |f| f as i32), events, revents: 0 };
    let mut fds = vec![entry(woken, poll::IN), entry(listener, poll::IN)];
    fds.extend(all.iter().map(|c| match c.sending {
        Some(_) => entry((!c.half).then(|| c.stream.fd()), poll::OUT),
        None => entry(Some(c.stream.fd()), poll::IN),
    }));
    let now = Instant::now();
    let due = all.iter().map(|c| c.due()).min();
    let mut timeout = due.map(|t| t.saturating_duration_since(now).as_millis() as u64 + 1);
    // What `POLL` cannot tell is looked at now and then.
    if listener.is_none() || all.iter().any(|c| c.half) {
        timeout = Some(timeout.unwrap_or(50).min(50));
    }
    let _ = fs::poll(&mut fds, timeout);
    let now = Instant::now();
    let mut events = fds[2..].iter();
    all.retain_mut(|c| {
        let e = events.next().map_or(0, |f| f.revents);
        let ready = e != 0 || (c.half && c.sending.is_some());
        (!ready || c.go_on(root, list, e & poll::HUP != 0)) && (now < c.due() || c.late())
    });
}

impl Connection {
    fn new(stream: TcpStream, from: Addr) -> Option<Connection> {
        stream.set_nonblocking().ok()?;
        let from = match from {
            Addr::V4(a) => std::net::Ipv4Addr::from(a).to_string(),
            Addr::V6(a) => std::net::Ipv6Addr::from(a).to_string(),
        };
        let now = Instant::now();
        Some(Connection { stream, from, input: Vec::new(), sending: None, waits: now, until: now + REQUEST, half: false })
    }

    fn due(&self) -> Instant {
        self.sending.as_ref().map_or(self.until, |s| s.window.0 + SLOWEST.1)
    }

    /// Its time is up. False if it has to go.
    fn late(&mut self) -> bool {
        match &mut self.sending {
            Some(s) if s.window.1 >= SLOWEST.0 => {
                s.window = (Instant::now(), 0);
                true
            }
            Some(_) => false,
            // Nothing was asked, so there is nothing to answer.
            None if self.input.is_empty() => false,
            None => {
                self.answer(answer::refuse(408), false, false, "-");
                self.send()
            }
        }
    }

    /// Reads and writes as much as goes without waiting. False when the connection is over.
    fn go_on(&mut self, root: &Path, list: bool, hup: bool) -> bool {
        if self.sending.is_none() && !self.receive() {
            return false;
        }
        // Several requests may have come together. They are not many: the input is small.
        loop {
            if self.sending.is_none() && !self.next(root, list) {
                return true;
            }
            if !self.send() {
                return false;
            }
            if self.sending.is_some() {
                self.half |= hup;
                return true;
            }
        }
    }

    fn receive(&mut self) -> bool {
        let mut buf = [0; 4096];
        match self.stream.recv(&mut buf) {
            Ok(n) if n > 0 => {
                if self.input.is_empty() {
                    let now = Instant::now();
                    (self.waits, self.until) = (now, now + REQUEST);
                }
                self.input.extend_from_slice(&buf[..n]);
                true
            }
            Err(e) => e == -err::EAGAIN || e == -err::EINTR,
            _ => false,
        }
    }

    /// Takes the next request and begins its answer. False if none is there yet.
    fn next(&mut self, root: &Path, list: bool) -> bool {
        match request::read(&self.input) {
            Ok(None) => return false,
            Ok(Some((r, used))) => {
                self.input.drain(..used);
                let what = format!("{} /{}", if r.head_only { "HEAD" } else { "GET" }, r.path.join("/").escape_debug());
                self.answer(answer::to(&r, root, list), r.keep, r.head_only, &what);
            }
            // Where the next request begins is not known any more.
            Err(status) => self.answer(answer::refuse(status), false, false, "-"),
        }
        true
    }

    fn answer(&mut self, a: Answer, keep: bool, head_only: bool, what: &str) {
        let _ = writeln!(io::stdout(), "{} {} {what} {}", self.from, a.status, a.body.size());
        let mut piece = a.head(keep, rt::time::now_ms() / 1000).into_bytes();
        let rest = match a.body {
            _ if head_only => None,
            Body::Text(t) => {
                piece.extend(t.into_bytes());
                None
            }
            Body::File(f, n) => Some((f, n)),
        };
        let now = Instant::now();
        self.sending = Some(Sending { piece, sent: 0, rest, keep, window: (now, 0), moved: now });
    }

    /// Sends until the network has enough. False when the connection is over.
    fn send(&mut self) -> bool {
        let Some(s) = &mut self.sending else { return true };
        // At most so many pieces before the others get their turn.
        for _ in 0..4 {
            if s.sent == s.piece.len() {
                match &mut s.rest {
                    Some((f, left)) if *left > 0 => {
                        s.piece.resize(PIECE.min(*left as usize), 0);
                        match f.read(&mut s.piece) {
                            // The file is shorter than it was. The client sees that something is missing.
                            Ok(0) | Err(_) => return false,
                            Ok(n) => {
                                s.piece.truncate(n);
                                s.sent = 0;
                                *left -= n as u64;
                            }
                        }
                    }
                    _ => {
                        let keep = s.keep;
                        self.sending = None;
                        let now = Instant::now();
                        (self.waits, self.until) = (now, now + IDLE);
                        return keep;
                    }
                }
            }
            match self.stream.send(&s.piece[s.sent..]) {
                Ok(n) if n > 0 => {
                    s.sent += n;
                    s.window.1 += n as u64;
                    s.moved = Instant::now();
                }
                Err(e) if e == -err::EAGAIN || e == -err::EINTR => return true,
                _ => return false,
            }
        }
        true
    }
}
