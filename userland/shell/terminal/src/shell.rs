//! A shell: what it remembers, and how it runs the steps of a line.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use abi::{err, open, sig};

use crate::builtins;
use crate::lang::{self, Aliases, Command, How, Step, When, Word, World};
use crate::prompt::Band;
use crate::screen::{Ink, Screen, Style, bits};
use crate::words;

/// Read when a tab opens: aliases, variables, anything that can be typed.
pub const START_FILE: &str = "/home/.terminalrc";
/// Lines typed before, the last ones at the end.
const HISTORY_FILE: &str = "/home/.terminal_history";
const MAX_HISTORY: usize = 1000;
/// A start file is not longer than this.
const MAX_SCRIPT: u64 = 256 * 1024;

pub const PLAIN: Style = Style { ink: Ink::Usual, ground: Ink::Usual, bits: 0 };
pub const DIM: Style = Style { bits: bits::DIM, ..PLAIN };
pub const ERROR: Style = Style { ink: Ink::Index(9), ..PLAIN };
pub const GOOD: Style = Style { ink: Ink::Index(10), ..PLAIN };
pub const FOLDER: Style = Style { ink: Ink::Index(12), ..PLAIN };
pub const TITLE: Style = Style { bits: bits::BOLD, ..PLAIN };

/// The text of an error of the system.
pub fn why(e: isize) -> &'static str {
    abi::err::name(e)
}

/// A panic elsewhere does not make what it held useless.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A file with commands. What it does is done for it and not for the user, who can be asked about it
/// ([`rt::permission`]).
#[derive(Debug)]
pub struct Script {
    path: String,
    text: String,
}

/// What a shell remembers from line to line.
#[derive(Debug, Clone)]
pub struct Shell {
    pub folder: String,
    /// The one before, for `cd -`.
    pub before: Option<String>,
    pub vars: BTreeMap<String, String>,
    pub aliases: Aliases,
    /// The aliases that a file has set, and that file.
    pub lent: BTreeMap<String, Arc<Script>>,
    /// The file whose lines run now.
    pub script: Option<Arc<Script>>,
    /// The result of the last command.
    pub status: i32,
    /// How long it took, in milliseconds.
    pub took: u64,
}

impl Shell {
    pub fn new(folder: &str, user: &str) -> Self {
        let vars = [("HOME", "/home"), ("USER", user), ("PATH", "/sys/apps:/home/apps"), ("PWD", folder)];
        Self {
            folder: folder.into(),
            before: None,
            vars: vars.iter().map(|(n, v)| ((*n).into(), (*v).into())).collect(),
            aliases: Aliases::new(),
            lent: BTreeMap::new(),
            script: None,
            status: 0,
            took: 0,
        }
    }

    /// The whole path of one that was typed.
    pub fn path(&self, p: &str) -> String {
        if p.starts_with('/') { normal(p) } else { normal(&format!("{}/{p}", self.folder)) }
    }

    pub fn go(&mut self, folder: String) {
        self.vars.insert("PWD".into(), folder.clone());
        self.before = Some(std::mem::replace(&mut self.folder, folder));
    }
}

impl World for Shell {
    fn var(&self, name: &str) -> Option<String> {
        if name == "?" { Some(self.status.to_string()) } else { self.vars.get(name).cloned() }
    }

    fn list(&self, folder: &str) -> Vec<(String, bool)> {
        let all = rt::fs::read_dir(&self.path(folder)).unwrap_or_default();
        all.iter().map(|e| (e.name().to_owned(), e.is_dir != 0)).filter(|e| e.0 != "." && e.0 != "..").collect()
    }
}

/// A path without `.`, `..` and doubled slashes.
pub fn normal(p: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for c in p.split('/') {
        match c {
            "" | "." => {}
            ".." => _ = parts.pop(),
            c => parts.push(c),
        }
    }
    format!("/{}", parts.join("/"))
}

/// The program that runs and its terminal.
#[derive(Debug, Default)]
pub struct Job {
    pub running: bool,
    /// Where typed keys go, once a program has a terminal.
    keys: Option<Fd>,
    pids: Vec<u32>,
    /// Lines typed while nobody could take them yet.
    ahead: VecDeque<String>,
    /// The beginning of a line that a program was given and did not read. It belongs to the prompt.
    left: String,
}

/// What the window and the shell share.
#[derive(Debug)]
pub struct Session {
    pub screen: Mutex<Screen<Band>>,
    pub shell: Mutex<Shell>,
    pub history: Arc<Mutex<Vec<String>>>,
    pub user: String,
    job: Mutex<Job>,
    /// The user wants the line to end.
    stop: AtomicBool,
    /// The window or tab is gone.
    closed: AtomicBool,
    /// `exit` was typed.
    pub exit: AtomicBool,
    /// There is no window: what is shown goes to the terminal that this program was started in.
    outside: bool,
}

/// How keys reach the program that runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keys {
    /// None runs: they belong to the prompt.
    Prompt,
    /// It gets whole lines. `shown` is off while it asks for a password.
    Lines { shown: bool },
    /// It gets every key.
    Raw,
}

impl Session {
    pub fn new(folder: &str, history: Arc<Mutex<Vec<String>>>) -> Arc<Self> {
        Arc::new(Self::make(folder, history, false))
    }

    /// One in a terminal that is already there.
    pub fn outside(folder: &str, history: Arc<Mutex<Vec<String>>>) -> Arc<Self> {
        Arc::new(Self::make(folder, history, true))
    }

    fn make(folder: &str, history: Arc<Mutex<Vec<String>>>, outside: bool) -> Self {
        let user = rt::user::name_of(rt::user::uid()).unwrap_or_else(|_| "user".into());
        Self {
            screen: Mutex::new(Screen::new(80, 24)),
            shell: Mutex::new(Shell::new(folder, &user)),
            history,
            job: Mutex::default(),
            // In the prompt a long name must not take the whole line.
            user: user.chars().take(16).collect(),
            stop: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            exit: AtomicBool::new(false),
            outside,
        }
    }

    pub fn is_running(&self) -> bool {
        lock(&self.job).running
    }

    pub fn print(&self, text: &str, style: Style) {
        if self.outside {
            let colored = rt::pty::is_terminal(1);
            self.write(if colored { crate::tty::styled(text, style) } else { text.into() }.as_bytes());
        } else {
            lock(&self.screen).print(text, style);
            alovira::waker().wake();
        }
    }

    /// Writes what a command shows, as it is.
    pub fn write(&self, b: &[u8]) {
        if self.outside {
            let mut rest = b;
            while !rest.is_empty() {
                match rt::fs::write_fd(1, rest) {
                    Ok(n) => rest = &rest[n..],
                    Err(e) if e == -err::EINTR => {}
                    Err(_) => return,
                }
            }
            return;
        }
        let mut s = lock(&self.screen);
        for (i, part) in b.split(|b| *b == b'\n').enumerate() {
            if i > 0 {
                s.feed(b"\r\n");
            }
            s.feed(part);
        }
        drop(s);
        alovira::waker().wake();
    }

    pub fn clear(&self) {
        if self.outside {
            self.write(b"\x1b[H\x1b[2J");
        } else {
            lock(&self.screen).clear();
        }
    }

    /// Columns and lines.
    pub fn size(&self) -> (usize, usize) {
        if self.outside { rt::pty::size(1).map_or((80, 24), |(lines, cols)| (cols.into(), lines.into())) } else { lock(&self.screen).size() }
    }

    /// Whether the work of a line should end early.
    pub fn stopped(&self) -> bool {
        self.outside && crate::tty::interrupted() || self.stop.load(Relaxed) || self.closed.load(Relaxed)
    }

    /// Who gets the keys now.
    pub fn keys(&self) -> Keys {
        let job = lock(&self.job);
        if !job.running {
            return Keys::Prompt;
        }
        let mode = job.keys.as_ref().and_then(|k| rt::pty::mode(k.0).ok()).unwrap_or(rt::pty::DEFAULT_MODE);
        if mode & rt::pty::ICANON == 0 { Keys::Raw } else { Keys::Lines { shown: mode & rt::pty::ECHO != 0 } }
    }

    /// What was typed for the last program, which did not read it.
    pub fn left(&self) -> String {
        std::mem::take(&mut lock(&self.job).left)
    }

    /// Sends bytes to the program. Returns whether it took them.
    pub fn send(&self, bytes: &[u8]) -> bool {
        let job = lock(&self.job);
        job.keys.as_ref().is_some_and(|k| rt::fs::write_fd(k.0, bytes) == Ok(bytes.len()))
    }

    /// Runs a line, or gives it to the program that runs.
    pub fn enter(self: &Arc<Self>, line: String) {
        let mut job = lock(&self.job);
        if job.running {
            match &job.keys {
                Some(k) => {
                    let mut data = line.into_bytes();
                    data.push(b'\n');
                    if rt::fs::write_fd(k.0, &data) != Ok(data.len()) {
                        self.print("(input not delivered: the program's input is closed or full)\n", ERROR);
                    }
                }
                // It waits for the program that starts, or for the next prompt.
                None => job.ahead.push_back(line),
            }
            return;
        }
        job.running = true;
        drop(job);
        self.work(Some(line));
    }

    /// Reads the start file in the background; what is typed meanwhile waits.
    pub fn start(self: &Arc<Self>) {
        lock(&self.job).running = true;
        self.work(None);
    }

    fn work(self: &Arc<Self>, first: Option<String>) {
        let own = self.clone();
        let run = move || {
            let mut next = first;
            loop {
                match next.take() {
                    Some(line) => own.run_typed(&line),
                    None => own.run_start_file(),
                }
                let mut job = lock(&own.job);
                next = job.ahead.pop_front().filter(|_| !own.closed.load(Relaxed));
                if next.is_none() {
                    job.running = false;
                    break;
                }
            }
            alovira::waker().wake();
        };
        if std::thread::Builder::new().name("shell".into()).spawn(run).is_err() {
            lock(&self.job).running = false;
            self.print("the system cannot start another thread\n", ERROR);
        }
    }

    fn run_typed(self: &Arc<Self>, line: &str) {
        self.stop.store(false, Relaxed);
        let mut shell = lock(&self.shell).clone();
        lock(&self.screen).command(Band::of(&shell), &crate::prompt::sign(&self.user), line);
        alovira::waker().wake();
        if line.trim().is_empty() {
            return;
        }
        if !line.starts_with(' ') {
            remember(&self.history, line);
        }
        let began = rt::time::uptime_ms();
        let mut run = Runner::typed(self);
        run.line(&mut shell, line);
        drop(run);
        lock(&self.screen).settle();
        shell.took = rt::time::uptime_ms().saturating_sub(began);
        *lock(&self.shell) = shell;
    }

    fn run_start_file(self: &Arc<Self>) {
        let mut shell = lock(&self.shell).clone();
        if rt::fs::exists(START_FILE) {
            let mut run = Runner::new(self);
            run.script(&mut shell, START_FILE);
            drop(run);
            lock(&self.screen).settle();
            shell.status = 0;
        }
        *lock(&self.shell) = shell;
    }

    /// Ctrl+C: ends what runs.
    pub fn interrupt(&self) {
        self.stop.store(true, Relaxed);
        let mut job = lock(&self.job);
        job.ahead.clear();
        if let Some(k) = &job.keys {
            let main = rt::pty::foreground(k.0).unwrap_or(0);
            // The terminal tells the program in front, which may do something else with it.
            let _ = rt::fs::write_fd(k.0, b"\x03");
            job.pids.iter().filter(|p| **p != main).for_each(|p| _ = rt::signal::send(*p, sig::INT));
        }
    }

    pub fn set_size(&self, cols: usize, lines: usize) {
        let mut screen = lock(&self.screen);
        if screen.size() == (cols, lines) {
            return;
        }
        screen.set_size(cols, lines);
        drop(screen);
        if let Some(k) = &lock(&self.job).keys {
            let _ = rt::pty::set_size(k.0, small(lines), small(cols));
        }
    }

    /// The tab is closed: programs hear that their terminal is gone.
    pub fn close(&self) {
        self.closed.store(true, Relaxed);
        let mut job = lock(&self.job);
        job.pids.iter().for_each(|p| _ = rt::signal::send(*p, sig::HUP));
        job.keys = None;
    }
}

fn small(n: usize) -> u16 {
    n.min(u16::MAX as usize) as u16
}

// ---- History ----

pub fn read_history() -> Vec<String> {
    let text = read_limited(HISTORY_FILE).unwrap_or_default();
    let mut all: Vec<String> = text.lines().filter(|l| !l.is_empty()).map(str::to_owned).collect();
    if all.len() > MAX_HISTORY {
        all.drain(..all.len() - MAX_HISTORY);
        // The file is made short again now and then.
        let _ = rt::fs::write(HISTORY_FILE, (all.join("\n") + "\n").as_bytes());
    }
    all
}

pub fn remember(history: &Mutex<Vec<String>>, line: &str) {
    let mut all = lock(history);
    if all.last().is_some_and(|l| l == line) {
        return;
    }
    all.push(line.into());
    if all.len() > 2 * MAX_HISTORY {
        all.drain(..MAX_HISTORY);
    }
    if !line.contains('\n')
        && let Ok(f) = rt::fs::File::open(HISTORY_FILE, open::WRITE | open::CREATE | open::APPEND)
    {
        let _ = f.write_all(format!("{line}\n").as_bytes());
    }
}

/// Empties the file of lines typed before.
pub fn forget_history() -> Result<(), isize> {
    if rt::fs::exists(HISTORY_FILE) { rt::fs::write(HISTORY_FILE, b"") } else { Ok(()) }
}

fn read_limited(path: &str) -> Result<String, isize> {
    if rt::fs::stat(path)?.size > MAX_SCRIPT {
        return Err(-err::E2BIG);
    }
    rt::fs::read_to_string(path)
}

// ---- Running ----

/// An open file, pipe or terminal of the system.
#[derive(Debug)]
pub struct Fd(pub usize);

impl Drop for Fd {
    fn drop(&mut self) {
        rt::fs::close_fd(self.0);
    }
}

/// Runs one of the terminal's own commands without a window, so that programs like `xargs` can use
/// them. Returns 127 if there is no such command.
pub fn alone(args: &[String]) -> i32 {
    let folder = std::env::current_dir().map_or_else(|_| "/".into(), |d| d.to_string_lossy().into_owned());
    let mut said = args.to_vec();
    words::plain(&mut said, &Shell::new(&folder, ""));
    let streams = [0, 1, 2].map(|fd| Stream::File(Arc::new(Fd(fd))));
    if said.is_empty() || !builtins::is_own(&said, &streams[0]) {
        // A plain word can stand for a program.
        let program = said.split_first().filter(|_| said != args);
        return program.and_then(|(name, rest)| std::process::Command::new(name).args(rest).status().ok()).map_or(127, |s| s.code().unwrap_or(128));
    }
    let args = said.as_slice();
    let session = Session::new(&folder, Arc::new(Mutex::new(read_history())));
    let mut shell = lock(&session.shell).clone();
    let mut c = builtins::Context::new(session, &mut shell, streams);
    let status = match args[0].as_str() {
        "source" | "." => c.fail(&format!("{}: this works only in the terminal itself", args[0])),
        _ => builtins::run(args, &mut c),
    };
    c.finish(status)
}

/// Where a command reads or writes.
#[derive(Debug, Clone)]
pub enum Stream {
    Terminal,
    File(Arc<Fd>),
}

/// The terminal that the programs of a line share.
struct Terminal {
    ours: Fd,
    theirs: Fd,
}

pub struct Runner<'a> {
    session: &'a Arc<Session>,
    terminal: Option<Terminal>,
    /// Files that run files.
    depth: usize,
    /// The user has typed what runs.
    typed: bool,
    /// What was typed ahead for a program that went on without the terminal.
    left: Option<Unread>,
}

impl<'a> Runner<'a> {
    pub fn new(session: &'a Arc<Session>) -> Self {
        Self { session, terminal: None, depth: 0, typed: false, left: None }
    }

    /// For a line that the user has typed.
    pub fn typed(session: &'a Arc<Session>) -> Self {
        let mut new = Self::new(session);
        new.typed = true;
        new
    }
}

/// What was typed for a program that did not read it.
#[derive(Debug, Default, PartialEq, Eq)]
struct Unread {
    /// Lines that end with Enter. They run after the program, as if they had been typed then.
    lines: Vec<String>,
    /// The beginning of one more. It goes to the prompt.
    rest: String,
}

impl Unread {
    fn of(text: &str) -> Self {
        // Other keys were for a program that takes each by itself: nothing of that is a command.
        if text.contains(|c: char| c.is_control() && c != '\n') {
            return Self { lines: Vec::new(), rest: text.chars().take_while(|c| !c.is_control()).collect() };
        }
        let mut lines: Vec<String> = text.split('\n').map(String::from).collect();
        let rest = lines.pop().unwrap_or_default();
        Self { lines, rest }
    }

    /// Takes what waits in a terminal.
    fn take(terminal: &Fd) -> Self {
        let mut all = Vec::new();
        let mut look = [abi::PollFd { fd: terminal.0 as i32, events: abi::poll::IN, revents: 0 }];
        let mut buf = [0; 1024];
        while rt::fs::poll(&mut look, Some(0)) == Ok(1) && look[0].revents & abi::poll::IN != 0 {
            match rt::fs::read_fd(terminal.0, &mut buf) {
                Ok(n) if n > 0 && all.len() < 4096 => all.extend_from_slice(&buf[..n]),
                _ => break,
            }
        }
        Self::of(&String::from_utf8_lossy(&all))
    }
}

impl Drop for Runner<'_> {
    fn drop(&mut self) {
        let left = match &self.terminal {
            Some(t) if self.typed && !self.session.stopped() => Unread::take(&t.theirs),
            _ => self.left.take().unwrap_or_default(),
        };
        let mut job = lock(&self.session.job);
        job.left = left.rest;
        // Before what was typed since then.
        left.lines.into_iter().rev().for_each(|line| job.ahead.push_front(line));
        job.keys = None;
        job.pids.clear();
    }
}

/// A command with everything filled in.
struct Ready {
    args: Vec<String>,
    streams: [Stream; 3],
    /// Variables for this command alone, on top of those of the shell.
    vars: Vec<(String, String)>,
}

impl Runner<'_> {
    fn fail(&self, text: &str) {
        self.session.print(&format!("{text}\n"), ERROR);
    }

    /// Runs a line and leaves its result in the shell.
    pub fn line(&mut self, shell: &mut Shell, line: &str) {
        match lang::parse(line, &shell.aliases) {
            Ok(steps) => {
                let mut acts = Vec::new();
                for s in lenders(line, shell, &steps) {
                    match rt::permission::act_for(&s.path, s.text.as_bytes(), self.typed) {
                        Ok(a) => acts.push(a),
                        Err(e) => return self.cannot_act(shell, &s.path, e),
                    }
                }
                self.steps(shell, &steps);
            }
            Err(e) => {
                self.fail(&e.0);
                shell.status = 2;
            }
        }
    }

    fn cannot_act(&self, shell: &mut Shell, path: &str, e: isize) {
        self.fail(&format!("{path}: {}", why(e)));
        shell.status = 1;
    }

    /// Runs the lines of a file.
    pub fn script(&mut self, shell: &mut Shell, path: &str) {
        if self.depth >= 16 {
            self.fail(&format!("{path}: files run each other without end"));
            shell.status = 1;
            return;
        }
        let text = match read_limited(path) {
            Ok(t) => t,
            Err(e) => {
                self.fail(&format!("{path}: {}", why(e)));
                shell.status = 1;
                return;
            }
        };
        let _acts = match rt::permission::act_for(path, text.as_bytes(), self.typed) {
            Ok(a) => a,
            Err(e) => return self.cannot_act(shell, path, e),
        };
        let script = Arc::new(Script { path: path.into(), text });
        let before = shell.script.replace(script.clone());
        self.depth += 1;
        for (i, line) in script.text.lines().enumerate() {
            if self.session.stopped() || self.session.exit.load(Relaxed) {
                break;
            }
            match lang::parse(line, &shell.aliases) {
                Ok(steps) => self.steps(shell, &steps),
                Err(e) => {
                    self.fail(&format!("{path}, line {}: {}", i + 1, e.0));
                    shell.status = 2;
                }
            }
        }
        self.depth -= 1;
        shell.script = before;
    }

    fn steps(&mut self, shell: &mut Shell, steps: &[Step]) {
        for step in steps {
            if self.session.stopped() {
                shell.status = 128 + sig::INT as i32;
                return;
            }
            let wanted = match step.when {
                When::Always => true,
                When::Worked => shell.status == 0,
                When::Failed => shell.status != 0,
            };
            if wanted && !self.session.exit.load(Relaxed) {
                shell.status = self.pipeline(shell, step);
            }
        }
    }

    fn pipeline(&mut self, shell: &mut Shell, step: &Step) -> i32 {
        let mut ready = Vec::new();
        let mut input = Stream::Terminal;
        for (i, c) in step.commands.iter().enumerate() {
            let (output, next) = if i + 1 < step.commands.len() {
                match rt::proc::pipe(0) {
                    Ok((r, w)) => (Stream::File(Arc::new(Fd(w))), Stream::File(Arc::new(Fd(r)))),
                    Err(e) => {
                        self.fail(&format!("|: {}", why(e)));
                        return 1;
                    }
                }
            } else {
                (Stream::Terminal, Stream::Terminal)
            };
            match prepare(shell, c, [std::mem::replace(&mut input, next), output, Stream::Terminal]) {
                Ok(r) => ready.push(r),
                Err(text) => {
                    self.fail(&text);
                    return 1;
                }
            }
        }
        // Names keep their values if there is no program that they are for.
        if let [r] = ready.as_mut_slice()
            && (r.args.is_empty() || builtins::is_own(&r.args, &r.streams[0]))
        {
            shell.vars.extend(r.vars.drain(..));
        }
        if step.background {
            return self.background(shell, ready);
        }
        if let [r] = ready.as_mut_slice() {
            if r.args.is_empty() {
                return 0;
            }
            if builtins::is_own(&r.args, &r.streams[0]) {
                let Ready { args, streams, .. } = ready.remove(0);
                return self.own(shell, &args, streams);
            }
        }
        self.programs(shell, ready)
    }

    /// Runs one of the shell's own commands right here, so that it can change the shell.
    fn own(&mut self, shell: &mut Shell, args: &[String], streams: [Stream; 3]) -> i32 {
        if let "source" | "." = args[0].as_str() {
            let Some(file) = args.get(1) else {
                self.fail("usage: source <file>");
                return 2;
            };
            let path = shell.path(file);
            shell.status = 0;
            self.script(shell, &path);
            return shell.status;
        }
        let mut c = builtins::Context::new(self.session.clone(), shell, streams);
        let r = builtins::run(args, &mut c);
        c.finish(r)
    }

    fn background(&mut self, shell: &Shell, ready: Vec<Ready>) -> i32 {
        for r in &ready {
            if r.args.is_empty() || builtins::is_own(&r.args, &r.streams[0]) {
                self.fail("&: only programs can run in the background");
                return 2;
            }
        }
        for r in ready {
            // What is typed is not for them, and a window has no terminal for what they write.
            let terminal = if self.session.outside { [-1, 1, 2] } else { [-1; 3] };
            let stdio = [0, 1, 2].map(|i| if let Stream::File(f) = &r.streams[i] { f.0 as i32 } else { terminal[i] });
            match spawn(shell, &r.args, &r.vars, stdio, false) {
                Ok(pid) => self.session.print(&format!("started {} (pid {pid})\n", r.args[0]), GOOD),
                Err((text, status)) => {
                    self.fail(&text);
                    return status;
                }
            }
        }
        0
    }

    /// Opens the terminal for programs, unless there is one.
    fn open_terminal(&mut self) -> Result<[usize; 3], String> {
        if self.session.outside {
            return Ok([0, 1, 2]);
        }
        if let Some(t) = &self.terminal {
            return Ok([t.theirs.0; 3]);
        }
        let (m, s) = rt::pty::open(rt::pty::MASTER_NONBLOCK).map_err(|e| format!("cannot open a terminal: {}", why(e)))?;
        let (ours, theirs) = (Fd(m), Fd(s));
        let (cols, lines) = lock(&self.session.screen).size();
        let _ = rt::pty::set_size(ours.0, small(lines), small(cols));
        let keys = rt::fs::dup(ours.0).map(Fd).map_err(|e| format!("cannot open a terminal: {}", why(e)))?;
        let mut job = lock(&self.session.job);
        // What was typed ahead is for the program.
        while let Some(line) = job.ahead.pop_front() {
            let _ = rt::fs::write_fd(keys.0, format!("{line}\n").as_bytes());
        }
        job.keys = Some(keys);
        let fd = theirs.0;
        self.terminal = Some(Terminal { ours, theirs });
        Ok([fd; 3])
    }

    fn programs(&mut self, shell: &Shell, ready: Vec<Ready>) -> i32 {
        let terminal = match self.open_terminal() {
            Ok(t) => t,
            Err(text) => {
                self.fail(&text);
                return 1;
            }
        };
        // One that was typed alone by its name. A script or a program under test may still write.
        let alone = match ready.as_slice() {
            [Ready { args, streams: [Stream::Terminal, Stream::Terminal, Stream::Terminal], .. }] => {
                let is_app = |n: &String| !n.contains('/') && !qb::is_script(n) && !["qb", "selftest"].contains(&n.as_str());
                self.typed && self.depth == 0 && self.terminal.is_some() && args.first().is_some_and(is_app)
            }
            _ => false,
        };
        let mut all: Vec<Part> = Vec::new();
        for Ready { args, streams, vars } in ready {
            if args.is_empty() {
                all.push(Part::Ended(0, None));
            } else if builtins::is_own(&args, &streams[0]) {
                all.push(self.thread(shell, args, streams));
            } else {
                let stdio = [0, 1, 2].map(|i| if let Stream::File(f) = &streams[i] { f.0 } else { terminal[i] } as i32);
                all.push(match spawn(shell, &args, &vars, stdio, self.typed) {
                    Ok(pid) => {
                        // Ctrl+C, new sizes and closing the window reach the last program.
                        let _ = rt::pty::set_foreground(self.terminal.as_ref().map_or(0, |t| t.ours.0), pid);
                        lock(&self.session.job).pids.push(pid);
                        Part::Program(args[0].rsplit('/').next().unwrap_or_default().into(), pid)
                    }
                    Err((text, status)) => {
                        self.fail(&text);
                        Part::Ended(status, None)
                    }
                });
            }
            // Its files are closed here: a pipe only ends when nobody holds it any more.
        }
        let has_window = self.wait(&mut all, alone);
        lock(&self.session.job).pids.clear();
        if has_window && let [Part::Program(name, pid)] = all.as_slice() {
            self.let_go(name, *pid);
            return 0;
        }
        match all.last() {
            Some(Part::Ended(status, _)) => *status,
            _ => 1,
        }
    }

    /// Runs one of the shell's own commands next to others, on a copy of the shell.
    fn thread(&self, shell: &Shell, args: Vec<String>, streams: [Stream; 3]) -> Part {
        let (mut shell, session) = (shell.clone(), self.session.clone());
        let work = move || {
            let mut c = builtins::Context::new(session, &mut shell, streams);
            let r = builtins::run(&args, &mut c);
            c.finish(r)
        };
        match std::thread::Builder::new().name("command".into()).spawn(work) {
            Ok(h) => Part::Thread(Some(h)),
            Err(_) => {
                self.fail("the system cannot start another thread");
                Part::Ended(1, None)
            }
        }
    }

    /// A program with a window of its own goes on, and the next line can be typed.
    fn let_go(&mut self, name: &str, pid: u32) {
        let Some(terminal) = self.terminal.take() else { return };
        self.left = Some(Unread::take(&terminal.theirs));
        lock(&self.session.job).keys = None;
        // It does not end with this terminal. Nobody is in front any more: closing the pair ends
        // who is, and that must not be this program either.
        let _ = rt::pty::set_foreground(terminal.ours.0, 0);
        self.session.print(&format!("{name} has its own window\n"), DIM);
        let read = move || {
            // All of it, not only the number: the pair stays open as long as the program runs.
            let terminal = terminal;
            let mut buf = [0; 1024];
            while rt::proc::wait_timeout(pid, 250).is_err_and(|e| e == -err::ETIMEDOUT || e == -err::EINTR) {
                // Nobody looks at what it still writes, but it must not wait for somebody to.
                while rt::fs::read_fd(terminal.ours.0, &mut buf).is_ok_and(|n| n > 0) {}
            }
        };
        let _ = std::thread::Builder::new().name("window".into()).stack_size(64 << 10).spawn(read);
    }

    /// Shows what the programs write until all have ended. With `alone` true comes back as soon as
    /// the program has a window and has written nothing.
    fn wait(&self, all: &mut [Part], alone: bool) -> bool {
        let (mut quiet, mut silent) = (0u64, true);
        loop {
            if self.session.closed.load(Relaxed) {
                return false;
            }
            // Look at who is left before reading: what they wrote before they ended is there.
            let busy = all.iter_mut().fold(false, |busy, p| p.is_busy() | busy);
            let some = self.show();
            if !busy {
                while self.show() {}
                self.tell(all);
                return false;
            }
            silent &= !some;
            if alone
                && silent
                && quiet >= 20
                && let [Part::Program(_, pid)] = all
                && rt::win::windows().iter().any(|w| w.pid == *pid)
            {
                return true;
            }
            quiet = if some { 0 } else { (quiet + 1).min(60) };
            if let Some(t) = &self.terminal {
                // Short programs should not seem to take long; the others may rest.
                let mut fds = [abi::PollFd { fd: t.ours.0 as i32, events: abi::poll::IN, revents: 0 }];
                if rt::fs::poll(&mut fds, Some(if quiet < 50 { 4 } else { 25 })).is_err() {
                    std::thread::sleep(Duration::from_millis(4));
                }
            } else {
                std::thread::sleep(Duration::from_millis(if quiet < 50 { 4 } else { 25 }));
            }
        }
    }

    /// Says how programs ended that did not do so by themselves.
    fn tell(&self, all: &[Part]) {
        for (name, text) in all.iter().filter_map(|p| if let Part::Ended(_, text) = p { text.as_ref() } else { None }) {
            if !self.session.outside {
                lock(&self.session.screen).fresh();
            }
            self.session.print(&format!("{name}: {text}\n"), ERROR);
        }
    }

    /// Reads what there is, but not without end. Returns whether there was something.
    fn show(&self) -> bool {
        let Some(t) = &self.terminal else { return false };
        let mut buf = [0u8; 8192];
        let mut some = false;
        for _ in 0..8 {
            let Ok(n @ 1..) = rt::fs::read_fd(t.ours.0, &mut buf) else { break };
            lock(&self.session.screen).feed(&buf[..n]);
            some = true;
        }
        if some {
            alovira::waker().wake();
        }
        some
    }
}

/// One command of a pipeline that runs.
enum Part {
    Program(String, u32),
    Thread(Option<std::thread::JoinHandle<i32>>),
    /// Its result, and who ended how if there is something to say.
    Ended(i32, Option<(String, String)>),
}

impl Part {
    fn is_busy(&mut self) -> bool {
        *self = match self {
            Self::Ended(..) => return false,
            Self::Thread(h) => {
                if h.as_ref().is_some_and(|h| !h.is_finished()) {
                    return true;
                }
                Self::Ended(h.take().and_then(|h| h.join().ok()).unwrap_or(1), None)
            }
            Self::Program(name, pid) => match rt::proc::wait_timeout(*pid, 0) {
                Ok(code) => {
                    let (status, text) = ending(code);
                    Self::Ended(status, text.map(|t| (std::mem::take(name), t)))
                }
                Err(e) if e == -err::ETIMEDOUT || e == -err::EINTR => return true,
                // Nobody knows how it ended.
                Err(_) => Self::Ended(1, None),
            },
        };
        false
    }
}

/// The result of a program and what to say about it, from its exit code.
pub fn ending(code: i32) -> (i32, Option<String>) {
    match code {
        c if c <= -100 => {
            let kind = -(c + 100);
            (128 + sig::for_fault(kind).unwrap_or(sig::ABRT) as i32, Some(format!("crashed ({})", abi::fault::name(kind))))
        }
        c if c < 0 => {
            let s = c.unsigned_abs();
            let text = match s {
                sig::INT | sig::PIPE => None,
                sig::KILL => Some("killed".into()),
                s => Some(format!("ended by {}", sig::name(s))),
            };
            (128 + s as i32, text)
        }
        c => (c, None),
    }
}

/// The files whose aliases change what a line means.
fn lenders(line: &str, shell: &Shell, steps: &[Step]) -> Vec<Arc<Script>> {
    let mut all: Vec<Arc<Script>> = Vec::new();
    for (name, script) in &shell.lent {
        let mut others = shell.aliases.clone();
        others.remove(name);
        let is_same = lang::parse(line, &others).is_ok_and(|s| s == steps);
        if !is_same && !all.iter().any(|s| Arc::ptr_eq(s, script)) {
            all.push(script.clone());
        }
    }
    all
}

/// Starts a program with the variables of the shell and `extra` ones. An error comes with the result it stands for.
/// `typed`: the user typed the command and waits for it.
pub fn spawn(shell: &Shell, args: &[String], extra: &[(String, String)], stdio: [i32; 3], typed: bool) -> Result<u32, (String, i32)> {
    let name = &args[0];
    let mut path = if name.contains('/') { shell.path(name) } else { name.clone() };
    let mut rest: Vec<&str> = args[1..].iter().map(String::as_str).collect();
    let script = qb::script(name, &shell.folder);
    if let Some(s) = &script {
        path = "qb".into();
        rest.splice(0..0, ["--start", s]);
    }
    let mut vars: BTreeMap<&str, &str> = shell.vars.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
    vars.extend(extra.iter().map(|(n, v)| (n.as_str(), v.as_str())));
    let vars: Vec<(&str, &str)> = vars.into_iter().collect();
    let start = if typed { rt::proc::spawn_typed } else { rt::proc::spawn_env };
    start(&path, &rest, &shell.folder, stdio, &vars).map_err(|e| match e {
        e if e == -err::ENOENT && qb::script(&format!("{name}.bas"), &shell.folder).is_some() => (format!("{name}: not found. Did you mean {name}.bas?"), 127),
        e if e == -err::ENOENT && !name.contains('/') => {
            let meant = words::nearest(name, &programs(shell)).map(|n| format!(" Did you mean {n}?")).unwrap_or_default();
            (format!("{name}: there is no such command.{meant} 'help' shows what you can do."), 127)
        }
        e if e == -err::ENOENT => (format!("{name}: {}", why(e)), 127),
        e => (format!("{name}: {}", why(e)), 126),
    })
}

/// The names of all programs.
pub fn programs(shell: &Shell) -> Vec<String> {
    let all = ["/sys/apps", "/home/apps"].into_iter().flat_map(|f| shell.list(f));
    all.filter(|(_, is_folder)| !is_folder).map(|(n, _)| n.strip_suffix(".oapp").unwrap_or(&n).to_owned()).collect()
}

/// Fills in the words of a command and opens its files.
fn prepare(shell: &Shell, c: &Command, mut streams: [Stream; 3]) -> Result<Ready, String> {
    let mut args = Vec::new();
    for w in &c.words {
        args.extend(lang::expand(w, shell).map_err(|e| e.0)?);
    }
    for r in &c.redirects {
        streams[r.fd as usize] = match r.how {
            How::Same(other) => streams[other as usize].clone(),
            how => {
                let name = one_name(&r.target, shell)?;
                let flags = match how {
                    How::Read => open::READ,
                    How::Append => open::WRITE | open::CREATE | open::APPEND,
                    _ => open::WRITE | open::CREATE | open::TRUNCATE,
                };
                let path = shell.path(&name);
                let f = rt::fs::File::open(&path, flags).map_err(|e| format!("{path}: {}", why(e)))?;
                let fd = f.fd();
                std::mem::forget(f);
                Stream::File(Arc::new(Fd(fd)))
            }
        };
    }
    // `[ a = b ]` is another way to write `test a = b`.
    if args.first().is_some_and(|a| a == "[") {
        if args.len() < 2 || args.pop().is_none_or(|a| a != "]") {
            return Err("[: the closing ] is missing".into());
        }
        args[0] = "test".into();
    }
    words::plain(&mut args, shell);
    let vars = c.sets.iter().map(|(name, value)| (name.clone(), lang::expand_one(value, shell))).collect();
    Ok(Ready { args, streams, vars })
}

fn one_name(w: &Word, shell: &Shell) -> Result<String, String> {
    match lang::expand(w, shell).map_err(|e| e.0)?.as_slice() {
        [one] if !one.is_empty() => Ok(one.clone()),
        _ => Err("one file has to follow `<` or `>`".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_whole_and_short() {
        let mut s = Shell::new("/home/a", "me");
        assert_eq!(s.path("b/../c/d/e/"), "/home/a/c/d/e");
        assert_eq!(s.path("/x/../../y"), "/y");
        assert_eq!(s.path(".."), "/home");
        assert_eq!(s.path(""), "/home/a");
        s.go("/tmp".into());
        assert_eq!((s.var("PWD").as_deref(), s.before.as_deref()), (Some("/tmp"), Some("/home/a")));
        s.status = 7;
        assert_eq!(s.var("?").as_deref(), Some("7"));
    }

    #[test]
    fn a_line_with_an_alias_from_a_file_is_done_for_the_file() {
        let mut s = Shell::new("/home", "me");
        let file = Arc::new(Script { path: "/home/start".into(), text: String::new() });
        s.aliases.extend([("ll", "ls -l"), ("mine", "ls -a"), ("again", "ll")].map(|(n, v)| (n.into(), v.into())));
        s.lent.insert("ll".into(), file);
        let lent = |line: &str| lenders(line, &s, &lang::parse(line, &s.aliases).unwrap()).len();
        assert_eq!([lent("ll"), lent("cd /; ll | wc"), lent("again")], [1, 1, 1]);
        assert_eq!([lent("ls"), lent("mine"), lent("echo ll"), lent("'ll'"), lent("")], [0; 5]);
    }

    #[test]
    fn whole_lines_typed_ahead_are_commands() {
        let of = |text| {
            let u = Unread::of(text);
            (u.lines.join("|"), u.lines.len(), u.rest)
        };
        assert_eq!(of(""), (String::new(), 0, String::new()));
        assert_eq!(of("ls -"), (String::new(), 0, "ls -".into()));
        assert_eq!(of("cd ก\nls\n"), ("cd ก|ls".into(), 2, String::new()));
        assert_eq!(of("ls\n\nec"), ("ls|".into(), 2, "ec".into()));
        // Keys for a program that takes each by itself.
        assert_eq!(of("a\u{1b}[A\nrm x\n"), (String::new(), 0, "a".into()));
        assert_eq!(of("rm x\n\u{3}"), (String::new(), 0, "rm x".into()));
    }

    #[test]
    fn endings_have_a_number() {
        assert_eq!(ending(0), (0, None));
        assert_eq!(ending(3), (3, None));
        assert_eq!(ending(-9), (137, Some("killed".into())));
        assert_eq!(ending(-2), (130, None), "Ctrl+C says enough");
        assert_eq!(ending(-15), (143, Some("ended by SIGTERM".into())));
        let (status, text) = ending(-100 - abi::fault::PAGE_FAULT);
        assert_eq!(status, 139);
        assert!(text.unwrap().starts_with("crashed ("));
    }
}
