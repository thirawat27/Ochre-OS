//! `services`: starts the services and watches them. One thread waits for everything: what the
//! services write, that one ends, and what `service` asks.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use abi::{PollFd, err, local, poll, sig, user};
use rt::{fs, proc, signal};

use crate::control::{self, Do};
use crate::file::{self, Service};
use crate::log::Log;
use crate::policy::{self, Next, Policy};

const BUILT_IN: &str = "/sys/services";
const ROOTS: &str = "/home/.ochre/services";
/// Which services root switched on or off.
const CHOICES: &str = "/home/.ochre/services/choices";
const ACCOUNTS: &str = "/home/.ochre/passwd";
const MOST_SERVICES: usize = 64;
/// A service has so long to end by itself.
const STOP: Duration = Duration::from_secs(5);
/// `service` has so long to say what it wants.
const ASK: Duration = Duration::from_secs(5);
const MOST_CLIENTS: usize = 16;
/// Of one user that is not root, so that nobody can keep root out.
const MOST_OF_ONE: usize = 4;
/// Less than a connection holds, so that an answer never waits for its reader.
const MOST_ANSWER: usize = 48 * 1024;

struct Run {
    pid: u32,
    since: Instant,
    /// It was asked to end, and is made to at this time.
    end_by: Option<Instant>,
}

struct Unit {
    name: String,
    /// What its file says, or what is wrong with it.
    file: Result<Service, String>,
    run: Option<Run>,
    /// The pipe that it writes to. Outlives it until everything is read.
    out: Option<fs::File>,
    /// When it is started again.
    again: Option<Instant>,
    /// Somebody wants it to run after it has ended (`restart`).
    restart: bool,
    policy: Policy,
    /// Why it does not run.
    said: String,
    log: Log,
}

struct Client {
    file: fs::File,
    since: Instant,
    line: Vec<u8>,
    uid: u32,
    /// The service whose end it waits for.
    waits: Option<String>,
}

struct Manager {
    units: Vec<Unit>,
    choices: Vec<(String, bool)>,
    clients: Vec<Client>,
}

static WAKE: AtomicUsize = AtomicUsize::new(0);
static END: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(s: u32) {
    if s != sig::CHLD {
        END.store(true, Ordering::Release);
    }
    // Ends the wait for the descriptors. If the pipe is full, it ends anyway.
    let _ = fs::write_fd(WAKE.load(Ordering::Acquire), b"!");
}

pub fn main() {
    if rt::user::uid() != user::ROOT {
        eprintln!("services: the system starts this; 'service' controls it");
        std::process::exit(1);
    }
    if let Err(e) = run() {
        rt::log(&format!("services: {}", err::name(e)));
        std::process::exit(1);
    }
}

fn run() -> Result<(), isize> {
    // Taken first: only one manager can have it.
    let listener = rt::local::listen(local::SERVICES, MOST_CLIENTS)?;
    let (woken, wake) = proc::pipe(abi::pipe::NONBLOCK_READ | abi::pipe::NONBLOCK_WRITE)?;
    WAKE.store(wake, Ordering::Release);
    for s in [sig::CHLD, sig::TERM, sig::INT] {
        signal::handle(s, on_signal)?;
    }
    if let Some(old) = std::env::args().nth(1).and_then(|a| a.parse().ok()) {
        end_children_of(old);
    }
    let _ = fs::mkdir("/home/.ochre").and_then(|()| rt::user::chmod("/home/.ochre", 0o700));
    let _ = fs::mkdir(ROOTS).and_then(|()| rt::user::chmod(ROOTS, 0o700));

    let mut m = Manager { units: Vec::new(), choices: Vec::new(), clients: Vec::new() };
    m.load();
    for i in 0..m.units.len() {
        if m.at_boot(i) {
            m.start(i);
        } else if let Err(e) = &m.units[i].file {
            rt::log(&format!("services: {}: {e}", m.units[i].name));
        }
    }
    rt::log(&format!("services: ready, {} of {} run", m.units.iter().filter(|u| u.run.is_some()).count(), m.units.len()));

    while !END.load(Ordering::Acquire) {
        m.wait_and_read(Some(listener), woken);
        m.tend();
    }
    m.clients.clear();
    fs::close_fd(listener);
    for u in &mut m.units {
        u.again = None;
        u.restart = false;
        u.ask_to_end();
    }
    while m.units.iter().any(|u| u.run.is_some()) {
        m.wait_and_read(None, woken);
        m.tend();
    }
    rt::log("services: all have ended");
    Ok(())
}

impl Unit {
    fn new(name: String, file: Result<Service, String>) -> Unit {
        Unit { name, file, run: None, out: None, again: None, restart: false, policy: Policy::default(), said: "off".into(), log: Log::default() }
    }

    /// Tells it to the system's log and to the one of the service.
    fn note(&mut self, text: &str) {
        rt::log(&format!("services: {} {text}", self.name));
        self.log.end_line(&clock());
        self.log.add(&clock(), &format!("({text})"));
    }

    fn ask_to_end(&mut self) {
        if let Some(r) = self.run.as_mut().filter(|r| r.end_by.is_none()) {
            r.end_by = Some(Instant::now() + STOP);
            let _ = signal::send(r.pid, sig::TERM);
        }
    }

    /// Its output, as far as there is some. False at its end.
    fn read(&mut self) -> bool {
        let mut buf = [0; 4096];
        match self.out.as_ref().map(|f| f.read(&mut buf)) {
            Some(Ok(n)) if n > 0 => {
                self.log.take(&clock(), &buf[..n]);
                true
            }
            Some(Err(e)) => e == -err::EAGAIN || e == -err::EINTR,
            _ => false,
        }
    }

    fn state(&self) -> String {
        match (&self.run, self.again) {
            (Some(r), _) if r.end_by.is_some() => format!("ending (pid {})", r.pid),
            (Some(r), _) => format!("runs (pid {}, for {})", r.pid, span(r.since.elapsed())),
            (None, Some(t)) => format!("starts again in {} ({})", span(t.saturating_duration_since(Instant::now())), self.said),
            _ => self.said.clone(),
        }
    }
}

impl Manager {
    /// Reads the service files again. What runs goes on, whatever they say now.
    fn load(&mut self) {
        let mut found: Vec<(String, Result<Service, String>)> = Vec::new();
        for folder in [BUILT_IN, ROOTS] {
            if let Err(e) = trusted(folder) {
                if fs::exists(folder) {
                    rt::log(&format!("services: {e}"));
                }
                continue;
            }
            for entry in fs::read_dir(folder).unwrap_or_default() {
                let Some(name) = entry.name().strip_suffix(file::ENDING).filter(|n| file::is_name(n)) else { continue };
                let read = read_trusted(&format!("{folder}/{}", entry.name())).and_then(|text| file::parse(&text));
                found.retain(|f| f.0 != name);
                found.push((name.to_owned(), read));
            }
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found.truncate(MOST_SERVICES);
        self.units.retain(|u| u.run.is_some() || found.iter().any(|f| f.0 == u.name));
        for u in &mut self.units {
            u.file = Err("its file is gone".into());
        }
        for (name, read) in found {
            match self.units.iter_mut().find(|u| u.name == name) {
                Some(u) => u.file = read,
                None => self.units.push(Unit::new(name, read)),
            }
        }
        self.units.sort_by(|a, b| a.name.cmp(&b.name));
        self.choices = read_trusted(CHOICES).map(|t| file::read_choices(&t)).unwrap_or_default();
    }

    fn at_boot(&self, i: usize) -> bool {
        let u = &self.units[i];
        let chosen = self.choices.iter().find(|c| c.0 == u.name).map(|c| c.1);
        u.file.as_ref().is_ok_and(|s| chosen.unwrap_or(s.boot))
    }

    fn choose(&mut self, name: &str, on: bool) -> Result<(), String> {
        self.choices.retain(|c| c.0 != name);
        self.choices.push((name.to_owned(), on));
        // A new file takes the place of the old one, so that there is always a whole one.
        let new = format!("{CHOICES}.new");
        let _ = fs::remove(&new);
        let text = file::write_choices(&self.choices);
        let saved = fs::File::create(&new).and_then(|f| f.write_all(text.as_bytes()).and_then(|()| f.sync())).and_then(|()| fs::rename(&new, CHOICES));
        saved.map_err(|e| format!("cannot save the choice: {}", err::name(e)))
    }

    fn start(&mut self, i: usize) {
        let u = &mut self.units[i];
        u.again = None;
        // What an earlier run left is of no use for the new one.
        u.out = None;
        match launch(&u.file) {
            Ok((pid, out)) => {
                u.run = Some(Run { pid, since: Instant::now(), end_by: None });
                u.out = Some(out);
                u.note(&format!("runs with pid {pid}"));
            }
            Err(e) => u.ended(&format!("cannot start: {e}"), 1, Duration::ZERO),
        }
    }

    /// Waits until something happens or is due, and takes what there is to read.
    fn wait_and_read(&mut self, listener: Option<usize>, woken: usize) {
        let entry = |fd: Option<usize>| PollFd { fd: fd.map_or(-1, |f| f as i32), events: poll::IN, revents: 0 };
        let mut fds = vec![entry(listener), entry(Some(woken))];
        fds.extend(self.units.iter().map(|u| entry(u.out.as_ref().map(|f| f.fd()))));
        fds.extend(self.clients.iter().map(|c| entry(c.waits.is_none().then(|| c.file.fd()))));
        let due = self.units.iter().flat_map(|u| [u.again, u.run.as_ref().and_then(|r| r.end_by)]).flatten();
        let due = due.chain(self.clients.iter().filter(|c| c.waits.is_none()).map(|c| c.since + ASK)).min();
        let timeout = due.map(|t| t.saturating_duration_since(Instant::now()).as_millis() as u64 + 1);
        if !fs::poll(&mut fds, timeout).is_ok_and(|n| n > 0) {
            return;
        }
        if fds[1].revents != 0 {
            let _ = fs::read_fd(woken, &mut [0; 256]);
        }
        let (of_units, of_clients) = fds[2..].split_at(self.units.len());
        for (u, f) in self.units.iter_mut().zip(of_units) {
            if f.revents != 0 && !u.read() {
                u.out = None;
            }
        }
        // The last first, because one that is done is taken out.
        for i in (0..self.clients.len()).rev() {
            if of_clients[i].revents != 0 {
                self.read_client(i);
            }
        }
        if fds[0].revents != 0
            && let Some(l) = listener
        {
            self.accept(l);
        }
    }

    /// Everything that time or the end of a process brings.
    fn tend(&mut self) {
        let now = Instant::now();
        for i in 0..self.units.len() {
            let u = &mut self.units[i];
            if let Some(r) = &mut u.run {
                match proc::wait_timeout(r.pid, 0) {
                    Err(e) if e == -err::ETIMEDOUT || e == -err::EINTR => {
                        if r.end_by.is_some_and(|t| now >= t) {
                            let _ = proc::kill(r.pid);
                            r.end_by = Some(now + STOP);
                        }
                        continue;
                    }
                    code => self.has_ended(i, code.unwrap_or(1)),
                }
            } else if u.again.is_some_and(|t| now >= t) {
                self.start(i);
            }
        }
        self.clients.retain(|c| c.waits.is_some() || now < c.since + ASK);
    }

    fn has_ended(&mut self, i: usize, code: i32) {
        let u = &mut self.units[i];
        let Some(r) = u.run.take() else { return };
        // Programs that it started do not stay behind.
        kill_tree(r.pid);
        // What it wrote last tells most about a crash. At most what the pipe holds.
        for _ in 0..16 {
            let mut fds = [PollFd { fd: u.out.as_ref().map_or(-1, |f| f.fd() as i32), events: poll::IN, revents: 0 }];
            if !fs::poll(&mut fds, Some(0)).is_ok_and(|n| n > 0) || !u.read() {
                break;
            }
        }
        let wanted = std::mem::take(&mut u.restart);
        if r.end_by.is_some() {
            u.said = "off".into();
            u.note("has ended");
            if wanted {
                self.start(i);
            }
        } else {
            u.ended(&policy::why(code), code, r.since.elapsed());
        }
        let name = self.units[i].name.clone();
        for c in std::mem::take(&mut self.clients) {
            if c.waits.as_ref() == Some(&name) {
                tell(&c.file, self.result(i, wanted));
            } else {
                self.clients.push(c);
            }
        }
    }

    fn accept(&mut self, listener: usize) {
        let Ok(fd) = rt::local::accept(listener, local::NONBLOCK) else { return };
        let file = fs::File::from_fd(fd);
        let Some(uid) = peer(fd) else { return };
        let of_one = self.clients.iter().filter(|c| c.uid == uid).count();
        let others = self.clients.iter().filter(|c| c.uid != user::ROOT).count();
        // Some places are always left for root.
        if uid != user::ROOT && (of_one >= MOST_OF_ONE || others >= MOST_CLIENTS - MOST_OF_ONE) || self.clients.len() >= MOST_CLIENTS {
            return tell(&file, Err("service: too many ask at once".into()));
        }
        self.clients.push(Client { file, since: Instant::now(), line: Vec::new(), uid, waits: None });
    }

    fn read_client(&mut self, i: usize) {
        let c = &mut self.clients[i];
        let mut buf = [0; control::MAX_LINE];
        match c.file.read(&mut buf) {
            Ok(n) if n > 0 => c.line.extend(&buf[..n]),
            Err(e) if e == -err::EAGAIN || e == -err::EINTR => return,
            _ => return drop(self.clients.remove(i)),
        }
        let end = c.line.iter().position(|b| *b == b'\n');
        if end.is_none() && c.line.len() <= control::MAX_LINE {
            return;
        }
        let mut c = self.clients.remove(i);
        let line = String::from_utf8_lossy(&c.line[..end.unwrap_or(0)]).into_owned();
        // Asked now, because it may have become another user since it connected.
        let uid = peer(c.file.fd());
        match control::parse(&line).zip(uid) {
            Some(((what, name), uid)) => match self.obey(what, name, uid) {
                Some(answer) => tell(&c.file, answer),
                None => {
                    c.waits = Some(name.to_owned());
                    self.clients.push(c);
                }
            },
            None => tell(&c.file, Err("service: this was not understood".into())),
        }
    }

    /// Does what a client wants. `None` if the answer has to wait for the end of the service.
    fn obey(&mut self, what: Do, name: &str, uid: u32) -> Option<Result<String, String>> {
        self.load();
        if what == Do::List {
            return Some(Ok(self.list()));
        }
        let found = self.units.iter().position(|u| u.name == name);
        // Nobody, if the file is wrong or there is no such account.
        let file = found.and_then(|i| self.units[i].file.as_ref().ok());
        let owner = file.and_then(|s| who(&s.user)).map(|w| w.0);
        let control = file.and_then(|s| who(s.control.as_ref()?)).map(|w| w.0);
        if !control::allowed(what, uid, owner, control) {
            return Some(Err(if what == Do::Log {
                "service: only root and the user of the service may read its log"
            } else {
                "service: only root may do this (try admin)"
            }
            .into()));
        }
        let Some(i) = found else { return Some(Err(format!("service: there is no service '{name}'"))) };
        let chosen = match what {
            Do::Enable => self.units[i].file.clone().map_err(|e| format!("service: {name}: {e}")).and_then(|_| self.choose(name, true)),
            Do::Disable => self.choose(name, false),
            _ => Ok(()),
        };
        if let Err(e) = chosen {
            return Some(Err(e));
        }
        let u = &mut self.units[i];
        match what {
            Do::List | Do::Status => return Some(Ok(self.status(i))),
            Do::Log => return Some(Ok(u.log.text())),
            Do::Start | Do::Enable | Do::Restart => {
                u.policy = Policy::default();
                match &u.run {
                    Some(r) if what == Do::Restart || r.end_by.is_some() => {
                        u.restart = true;
                        u.ask_to_end();
                        return None;
                    }
                    Some(_) => {}
                    None => self.start(i),
                }
            }
            Do::Stop | Do::Disable => {
                u.restart = false;
                if u.run.is_some() {
                    u.ask_to_end();
                    return None;
                }
                u.again = None;
                u.said = "off".into();
            }
        }
        Some(self.result(i, matches!(what, Do::Start | Do::Enable | Do::Restart)))
    }

    fn result(&self, i: usize, should_run: bool) -> Result<String, String> {
        let u = &self.units[i];
        let text = format!("{}: {}", u.name, u.state());
        if should_run && u.run.is_none() { Err(text) } else { Ok(text) }
    }

    fn list(&self) -> String {
        let wide = self.units.iter().map(|u| u.name.len()).max().unwrap_or(0);
        let line = |(i, u): (usize, &Unit)| {
            let boot = if self.at_boot(i) { "at boot" } else { "       " };
            format!("{:wide$}  {boot}  {}\n", u.name, u.file.as_ref().map_or_else(|e| format!("wrong file: {e}"), |_| u.state()))
        };
        self.units.iter().enumerate().map(line).collect()
    }

    fn status(&self, i: usize) -> String {
        let u = &self.units[i];
        let mut text = format!("{}: {}\n", u.name, u.state());
        match &u.file {
            Ok(s) => {
                let command = [&s.program].into_iter().chain(&s.arguments).map(String::as_str).collect::<Vec<_>>().join(" ");
                let boot = if self.at_boot(i) { "yes" } else { "no" };
                text += &format!("  about    {}\n  program  {command}\n  user     {}\n  at boot  {boot}\n", s.about, s.user);
            }
            Err(e) => text += &format!("  wrong file: {e}\n"),
        }
        text
    }
}

impl Unit {
    /// It ended although nobody asked it to.
    fn ended(&mut self, why: &str, code: i32, ran: Duration) {
        let restart = self.file.as_ref().map_or(file::Restart::Never, |s| s.restart);
        self.said = why.to_owned();
        match self.policy.ended(restart, code, ran) {
            Next::Stay => self.note(&format!("does not run: {why}")),
            Next::Again(wait) => {
                self.again = Some(Instant::now() + wait);
                self.note(&format!("starts again in {}: {why}", span(wait)));
            }
            Next::GiveUp => {
                self.said = format!("given up: {why}");
                self.note(&format!("is given up after {} quick ends: {why}", policy::MOST_QUICK));
            }
        }
    }
}

/// Starts the program of a service; gives its pid and what it writes.
fn launch(file: &Result<Service, String>) -> Result<(u32, fs::File), String> {
    let s = file.as_ref().map_err(String::clone)?;
    let (uid, gid) = who(&s.user).ok_or_else(|| format!("there is no user '{}'", s.user))?;
    if uid == user::ROOT {
        // Otherwise whoever can change the program would be root.
        trusted(&s.program)?;
    }
    if !fs::stat(&s.program).is_ok_and(|st| st.is_dir == 0) {
        return Err(format!("there is no program {}", s.program));
    }
    let say = |e: isize| err::name(e).to_owned();
    let nothing = fs::File::open("/dev/null", abi::open::READ).map_err(say)?;
    let (r, w) = proc::pipe(0).map_err(say)?;
    let (r, w) = (fs::File::from_fd(r), fs::File::from_fd(w));
    let name = rt::user::name_of(uid).unwrap_or_else(|_| uid.to_string());
    let args: Vec<&str> = s.arguments.iter().map(String::as_str).collect();
    let stdio = [nothing.fd() as i32, w.fd() as i32, w.fd() as i32];
    let pid = proc::spawn_as(&s.program, &args, "/", stdio, &[("USER", &name), ("HOME", "/home")], (uid, gid)).map_err(say)?;
    Ok((pid, r))
}

fn who(user: &str) -> Option<(u32, u32)> {
    file::who(user, &fs::read_to_string(ACCOUNTS).unwrap_or_default())
}

/// The user at the other end of a connection.
fn peer(fd: usize) -> Option<u32> {
    let pid = rt::local::peer(fd).ok()?;
    fs::stat(&format!("/proc/{pid}")).ok().map(|s| s.uid)
}

fn tell(to: &fs::File, answer: Result<String, String>) {
    let (first, mut text) = match answer {
        Ok(t) => ("ok", t),
        Err(t) => ("error", t),
    };
    // The end of a log is what counts.
    if text.len() > MOST_ANSWER {
        text.drain(..text.ceil_char_boundary(text.len() - MOST_ANSWER));
    }
    // It may have gone away.
    let _ = to.write_all(format!("{first}\n{text}\n").as_bytes());
}

/// Whether only root can change what is at `path`: it and every folder above belong to root, are no
/// links and cannot be written by others. In a sticky folder (`/home`) others can only add names.
fn trusted(path: &str) -> Result<(), String> {
    // The system image is read-only.
    if path.starts_with("/sys/") && !path.contains("/../") {
        return Ok(());
    }
    let ends = path.char_indices().filter(|(i, c)| *c == '/' && *i > 0).map(|(i, _)| i).chain([path.len()]);
    for end in ends {
        let part = &path[..end];
        let st = fs::lstat(part).map_err(|e| format!("{part}: {}", err::name(e)))?;
        let sticky = st.is_dir != 0 && st.mode & 0o1000 != 0;
        if st.is_link != 0 || st.uid != user::ROOT || (st.mode & 0o022 != 0 && !sticky) {
            return Err(format!("{part} can be changed by others than root"));
        }
    }
    Ok(())
}

fn read_trusted(path: &str) -> Result<String, String> {
    trusted(path)?;
    let st = fs::stat(path).map_err(|e| err::name(e).to_owned())?;
    if st.is_dir != 0 || st.size > file::MAX_FILE {
        return Err("it is too large for a service file".into());
    }
    fs::read_to_string(path).map_err(|e| err::name(e).to_owned())
}

/// Ends what a manager left that crashed: nobody watches it.
fn end_children_of(old: u32) {
    let left: Vec<u32> = proc::ps().iter().filter(|p| p.ppid == old).map(|p| p.pid).collect();
    for pid in &left {
        let _ = signal::send(*pid, sig::TERM);
    }
    let until = Instant::now() + STOP;
    for pid in left {
        while proc::wait_timeout(pid, until.saturating_duration_since(Instant::now()).as_millis() as u64) == Err(-err::EINTR) {}
        let _ = proc::kill(pid);
        kill_tree(pid);
    }
}

/// Kills every process that `pid` started, and what those started.
pub fn kill_tree(pid: u32) {
    let all = proc::ps();
    let mut from = vec![pid];
    while let Some(parent) = from.pop() {
        for p in all.iter().filter(|p| p.ppid == parent && p.pid != parent) {
            let _ = proc::kill(p.pid);
            from.push(p.pid);
        }
    }
}

fn clock() -> String {
    let (_, _, _, h, m, s) = rt::time::civil(rt::time::local_secs());
    format!("{h:02}:{m:02}:{s:02}")
}

fn span(d: Duration) -> String {
    match d.as_secs() {
        s @ 0..60 => format!("{s} s"),
        s @ 60..3600 => format!("{} min", s / 60),
        s @ 3600..86400 => format!("{} h {} min", s / 3600, s / 60 % 60),
        s => format!("{} days", s / 86400),
    }
}
