//! The commands that are a part of the terminal: they change it, or belong to the system.

use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

use abi::{config, err, sig};

use crate::lang::is_name_of_variable;
use crate::screen::Style;
use crate::shell::{DIM, ERROR, FOLDER, GOOD, PLAIN, Session, Shell, Stream, TITLE, lock, spawn, why};
use crate::words;

/// Every command of the terminal itself, for completing and for `type`.
pub const NAMES: [&str; 50] = [
    ".", "alias", "cat", "cd", "clear", "cp", "date", "df", "dmesg", "echo", "env", "exit", "export", "help", "history", "http", "ip", "kill", "lang", "ln",
    "ls", "man", "mem", "mkdir", "mv", "open", "ping", "ping6", "power", "ps", "pwd", "readlink", "reboot", "res", "rm", "run", "shutdown", "source", "theme",
    "touch", "type", "tz", "unalias", "uname", "unset", "uptime", "write", "[", "logout", ":",
];

/// Whether the shell does this itself.
pub fn is_own(args: &[String], input: &Stream) -> bool {
    match args[0].as_str() {
        // What is typed can only be read by a program.
        "cat" if !args[1..].iter().any(|a| a != "-") && matches!(input, Stream::Terminal) => false,
        // With arguments it starts a program.
        "env" if args.len() > 1 => false,
        name => NAMES.contains(&name),
    }
}

/// Where a command writes to.
pub struct Out {
    stream: Stream,
    session: Arc<Session>,
    waiting: Vec<u8>,
    /// Why writing failed. Nothing is written after that.
    pub failed: Option<isize>,
}

impl Out {
    /// Whether people read it right here.
    pub fn is_screen(&self) -> bool {
        matches!(self.stream, Stream::Terminal)
    }

    pub fn bytes(&mut self, b: &[u8]) {
        if self.is_screen() {
            self.session.write(b);
            return;
        }
        self.waiting.extend_from_slice(b);
        if self.waiting.len() > 16 * 1024 {
            self.flush();
        }
    }

    pub fn styled(&mut self, text: &str, style: Style) {
        if self.is_screen() {
            self.session.print(&format!("{text}\n"), style);
        } else {
            self.line(text);
        }
    }

    pub fn line(&mut self, text: &str) {
        self.bytes(text.as_bytes());
        self.bytes(b"\n");
    }

    pub fn flush(&mut self) {
        let Stream::File(f) = &self.stream else { return };
        let mut rest = self.waiting.as_slice();
        while !rest.is_empty() && self.failed.is_none() {
            match rt::fs::write_fd(f.0, rest) {
                Ok(n) => rest = &rest[n..],
                Err(e) if e == -err::EINTR => {}
                Err(e) => self.failed = Some(e),
            }
        }
        self.waiting.clear();
    }
}

/// What a command works with.
pub struct Context<'a> {
    pub shell: &'a mut Shell,
    pub session: Arc<Session>,
    pub input: Stream,
    pub out: Out,
    pub err: Out,
}

impl<'a> Context<'a> {
    pub fn new(session: Arc<Session>, shell: &'a mut Shell, [input, out, err]: [Stream; 3]) -> Self {
        let to = |stream| Out { stream, session: session.clone(), waiting: Vec::new(), failed: None };
        Self { shell, input, out: to(out), err: to(err), session: session.clone() }
    }

    /// Whether to stop: Ctrl+C, or nobody reads any more.
    fn stopped(&self) -> bool {
        self.session.stopped() || self.out.failed.is_some()
    }

    pub fn fail(&mut self, text: &str) -> i32 {
        self.out.flush();
        self.err.styled(text, ERROR);
        self.err.flush();
        1
    }

    fn usage(&mut self, text: &str) -> i32 {
        self.fail(&format!("usage: {text}"));
        2
    }

    /// Writes what is left. Returns the result of the command.
    pub fn finish(mut self, status: i32) -> i32 {
        self.out.flush();
        match self.out.failed {
            // Whoever read it had enough.
            Some(e) if e == -err::EPIPE => 128 + sig::PIPE as i32,
            Some(e) => self.fail(&format!("cannot write: {}", why(e))),
            None => status,
        }
    }
}

/// Does something slow elsewhere, so that Ctrl+C works meanwhile. `None` if it was pressed.
fn patiently<T: Send + 'static>(c: &Context, work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (done, result) = std::sync::mpsc::channel();
    std::thread::Builder::new().name("slow".into()).spawn(move || _ = done.send(work())).ok()?;
    loop {
        match result.recv_timeout(Duration::from_millis(40)) {
            Ok(r) => return Some(r),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) if !c.stopped() => {}
            Err(_) => return None,
        }
    }
}

const STOPPED: i32 = 128 + sig::INT as i32;

/// Splits what begins with `-` from the rest: the letters, and the other arguments.
fn flags<'a>(args: &'a [String], known: &str) -> Result<(String, Vec<&'a str>), String> {
    let (mut letters, mut rest, mut only_names) = (String::new(), Vec::new(), false);
    for a in args {
        match a.strip_prefix('-') {
            Some("-") if !only_names => only_names = true,
            Some(l) if !l.is_empty() && !only_names => {
                if let Some(bad) = l.chars().find(|c| !known.contains(*c)) {
                    return Err(format!("unknown option -{bad}"));
                }
                letters.push_str(l);
            }
            _ => rest.push(a.as_str()),
        }
    }
    Ok((letters, rest))
}

pub fn run(args: &[String], c: &mut Context) -> i32 {
    let name = args[0].as_str();
    let rest = &args[1..];
    let first = rest.first().map(String::as_str);
    match name {
        ":" => 0,
        "help" | "man" => help(first, c),
        "clear" => {
            c.session.clear();
            0
        }
        "exit" | "logout" => {
            c.session.exit.store(true, Relaxed);
            match first {
                // As it was after the command before.
                None => c.shell.status,
                Some(n) => match n.parse::<i32>() {
                    Ok(n) => n & 255,
                    Err(_) => {
                        c.fail(&format!("exit: {n}: not a number"));
                        2
                    }
                },
            }
        }
        "echo" => {
            let (text, end) = if first == Some("-n") { (&rest[1..], "") } else { (rest, "\n") };
            c.out.bytes((text.join(" ") + end).as_bytes());
            0
        }
        "pwd" => {
            let folder = c.shell.folder.clone();
            c.out.line(&folder);
            0
        }
        "env" => {
            let all: Vec<String> = c.shell.vars.iter().map(|(n, v)| format!("{n}={v}")).collect();
            all.iter().for_each(|l| c.out.line(l));
            0
        }
        "history" => history(first, c),
        "cd" => change_folder(first, c),
        "alias" | "unalias" | "export" | "unset" => remember(name, rest, c),
        "type" => rest.iter().fold(0, |status, n| status.max(tell_type(n, c))),
        "ls" | "ln" | "readlink" | "cat" | "write" | "touch" | "mkdir" | "rm" | "mv" | "cp" => files(name, rest, c),
        "kill" => kill(rest, c),
        "run" => {
            if rest.is_empty() {
                return c.usage("run <app> [args]");
            }
            match spawn(c.shell, rest, &[], [-1; 3], false) {
                Ok(pid) => {
                    c.out.styled(&format!("started {} (pid {pid})", rest[0]), GOOD);
                    0
                }
                Err((text, status)) => {
                    c.fail(&format!("run: {text}"));
                    status
                }
            }
        }
        "open" => {
            if rest.is_empty() {
                return c.usage("open <file>…");
            }
            rest.iter().fold(0, |status, f| status.max(open(f, c)))
        }
        "ps" | "mem" | "uptime" | "uname" | "power" | "date" | "dmesg" | "df" | "ip" => tell(name, c),
        "tz" => match first.and_then(|v| v.trim_start_matches('+').parse::<i64>().ok()).filter(|h| (-12..=14).contains(h)) {
            Some(h) => match rt::config_set(config::TZ_OFFSET, h * 60) {
                Ok(()) => {
                    c.out.line(&format!("time zone set to UTC{h:+}"));
                    0
                }
                Err(e) => c.fail(&format!("tz: {}", why(e))),
            },
            None => c.usage("tz <hours, e.g. +7>"),
        },
        "ping" | "ping6" => ping(name, rest, c),
        "http" => http(rest, c),
        "lang" => match first {
            Some(l @ ("th" | "en")) => set(config::LANGUAGE, "language", i64::from(l == "th"), c),
            _ => c.usage("lang en|th"),
        },
        "theme" => {
            let now = rt::config_get(config::THEME);
            match first {
                Some("dark") => set(config::THEME, "theme", now | 1, c),
                Some("light") => set(config::THEME, "theme", now & !1, c),
                _ => c.usage("theme light|dark"),
            }
        }
        "res" => resolution(first, c),
        "shutdown" => c.fail(&format!("shutdown: {}", why(rt::shutdown()))),
        "reboot" => c.fail(&format!("reboot: {}", why(rt::reboot()))),
        _ => c.fail(&format!("{name}: there is no such command. 'help' shows what you can do.")),
    }
}

fn set(key: usize, name: &str, value: i64, c: &mut Context) -> i32 {
    if let Err(e) = rt::config_set(key, value) {
        return c.fail(&format!("{name}: {}", why(e)));
    }
    rt::settings::store(name, value);
    0
}

/// What the terminal can do itself, and how it is written. `help all` shows it.
const COMMANDS: [(&str, &str); 26] = [
    ("help [name], man [name]", "show this help, or explain one command"),
    ("ls [-l] [-a] [dir]", "list files (-l: permissions and owners, -a: hidden ones)"),
    ("cd <dir> / cd - / pwd", "change / go back / show directory"),
    ("cat <file>", "print a file"),
    ("write <file> <text>", "write text to a file"),
    ("mkdir [-p], rm [-r], mv, cp, touch", "manage files"),
    ("ln -s <target> <link>, readlink", "symbolic links"),
    ("chmod <mode> <file>, chown <user> <file>", "permissions and owners"),
    ("whoami, id, passwd", "your account; set your password"),
    ("admin <program> [args]", "run a program as root (asks your password)"),
    ("ps", "list processes"),
    ("kill [-SIG] <pid>", "send a signal (default TERM; -9 ends at once)"),
    ("run <app> [args]", "start an app in the background (e.g. run notepad)"),
    ("<program> [args]", "run a program here and show its output"),
    ("open <file>", "open a file with its app"),
    ("mem, df, uptime, uname, power", "system information"),
    ("dmesg", "kernel log"),
    ("date, tz <+7>", "date and time zone"),
    ("ip, ping|ping6 <host>, http get <http(s)://url>", "networking"),
    ("lang en|th, theme light|dark", "appearance"),
    ("res [WxH]", "show or set the screen resolution"),
    ("alias ll='ls -l', unalias, type", "short names; what a name stands for"),
    ("NAME=value, export, unset, $NAME", "variables of the terminal"),
    ("source <file>", "run the lines of a file"),
    ("echo [-n] <text>, clear, history [-c]", "print a text, empty the screen, lines typed before (-c: forget them)"),
    ("shutdown, reboot, exit, logout", "turn off or start again the computer, close the terminal"),
];

/// How commands go together.
const JOINING: [(&str, &str); 6] = [
    ("a | b", "b reads what a writes"),
    ("a > file, a >> file, a < file", "write to, add to, read from a file"),
    ("a 2> file, a 2>&1", "errors to a file, or to where the rest goes"),
    ("a && b, a || b, a ; b", "b if a worked, if it failed, in any case"),
    ("*.txt, ?, [a-z], ~", "names that fit; your home folder"),
    ("'text', \"$NAME text\", \\", "signs that mean themselves"),
];

/// Keys of the terminal.
const KEYS: [(&str, &str); 6] = [
    ("Tab", "complete a command or a name"),
    ("Up, Down, Ctrl+R", "lines typed before; find one of them"),
    ("Ctrl+F", "find in the output"),
    ("Ctrl+C / Ctrl+D", "stop the program / end its input"),
    ("Ctrl+T, Ctrl+Shift+W, Ctrl+Tab", "new tab, close it, the next one"),
    ("Ctrl+plus, Ctrl+minus, Ctrl+0", "size of the text"),
];

fn help(topic: Option<&str>, c: &mut Context) -> i32 {
    if let Some(name) = topic {
        if name == "all" {
            return help_all(c);
        }
        let status = explain(name, c);
        rt::log(&format!("terminal: help {name}: {}", if status == 0 { "ok" } else { "nothing" }));
        return status;
    }
    let thai = rt::config_get(config::LANGUAGE) == 1;
    for (title, title_thai, all) in words::GROUPS {
        c.out.styled(if thai { title_thai } else { title }, TITLE);
        for w in all {
            let how = format!("{} {}", w.names[0], w.more);
            c.out.line(&if thai { format!("  {how:<30} {} ({})", w.does_thai, w.thai[0]) } else { format!("  {how:<30} {}", w.does) });
        }
    }
    let more = if thai {
        "พิมพ์ชื่อโฟลเดอร์หรือไฟล์เพื่อไปที่นั่นหรือเปิดได้เลย\nกด Tab เพื่อเติมชื่อ และ F1 เปิดหน้าช่วยเหลือ"
    } else {
        "The name of a folder alone goes there, that of a file opens it.\nTab completes names, and F1 opens the pages of Help."
    };
    c.out.styled(more, DIM);
    0
}

/// Every command of the terminal itself, and how to join them.
fn help_all(c: &mut Context) -> i32 {
    for (title, all) in [("Commands:", &COMMANDS[..]), ("Joining commands:", &JOINING), ("Keys:", &KEYS)] {
        c.out.styled(title, TITLE);
        for (name, does) in all {
            c.out.line(&format!("  {name:<34} {does}"));
        }
    }
    c.out.styled("More: grep, find, sort, less, tar, wget and others. 'help NAME' explains one, F1 opens the pages of Help.", DIM);
    0
}

/// The lines of [`COMMANDS`] about a command. `chmod <mode> <file>, chown <user> <file>` is about two.
fn lines_about(name: &str) -> impl Iterator<Item = &'static (&'static str, &'static str)> {
    COMMANDS.iter().filter(move |(how, _)| how.split([',', '/', '|']).any(|part| part.split_whitespace().next() == Some(name)))
}

/// `help NAME`: a command of the terminal, a page of Help, or what a program says itself.
fn explain(name: &str, c: &mut Context) -> i32 {
    let mut found = false;
    if let Some(w) = words::find(&name.to_lowercase()) {
        found = true;
        let thai = rt::config_get(config::LANGUAGE) == 1;
        c.out.styled(&format!("{} {}", w.names[0], w.more), TITLE);
        c.out.line(&format!("  {}", if thai { w.does_thai } else { w.does }));
        let others: Vec<&str> = w.names[1..].iter().chain(w.thai).chain(&w.stands_for[..1]).copied().filter(|n| *n != w.names[0]).collect();
        c.out.styled(&format!("  = {}", others.join(", ")), DIM);
    }
    for (how, does) in lines_about(name) {
        found = true;
        c.out.styled(how, TITLE);
        c.out.line(&format!("  {does}"));
    }
    if found {
        return 0;
    }
    let page = manual::page_for_terminal(name);
    if let Some(text) = &page {
        text.lines().for_each(|l| c.out.line(l));
        return 0;
    }
    match program_path(name) {
        Some(_) => {
            c.out.line(&format!("{name} is a program. '{name} --help' shows its options."));
            0
        }
        None => c.fail(&format!("help: nothing about {name} ('help' lists the commands, 'manual --list' the pages)")),
    }
}

fn history(first: Option<&str>, c: &mut Context) -> i32 {
    if first == Some("-c") {
        lock(&c.session.history).clear();
        return crate::shell::forget_history().map_or_else(|e| c.fail(&format!("history: {}", why(e))), |()| 0);
    }
    let all: Vec<String> = lock(&c.session.history).iter().enumerate().map(|(i, h)| format!("{:4}  {h}", i + 1)).collect();
    for l in all {
        c.out.line(&l);
    }
    0
}

fn change_folder(first: Option<&str>, c: &mut Context) -> i32 {
    let to = match first {
        Some("-") => match c.shell.before.clone() {
            Some(b) => b,
            None => return c.fail("cd: there is no folder to go back to"),
        },
        Some(p) => c.shell.path(p),
        None => c.shell.vars.get("HOME").map_or_else(|| "/home".into(), |h| c.shell.path(h)),
    };
    match rt::fs::stat(&to) {
        Ok(s) if s.is_dir != 0 => {
            c.shell.go(to);
            0
        }
        Ok(_) => c.fail(&format!("cd: {to}: not a directory")),
        Err(e) => c.fail(&format!("cd: {to}: {}", why(e))),
    }
}

/// `alias`, `unalias`, `export` and `unset`.
fn remember(name: &str, rest: &[String], c: &mut Context) -> i32 {
    let aliases = name.ends_with("alias");
    let show = |n: &str, v: &str| if aliases { format!("alias {n}={}", crate::lang::quote(v)) } else { format!("{n}={}", crate::lang::quote(v)) };
    if rest.is_empty() {
        if name.starts_with("un") {
            return c.usage(&format!("{name} <name>…"));
        }
        let all: Vec<String> = if aliases { &c.shell.aliases } else { &c.shell.vars }.iter().map(|(n, v)| show(n, v)).collect();
        all.iter().for_each(|l| c.out.line(l));
        return 0;
    }
    let mut status = 0;
    for a in rest {
        if aliases {
            // One from a file is not what the user typed.
            match &c.shell.script {
                Some(s) => _ = c.shell.lent.insert(a.split('=').next().unwrap_or(a).into(), s.clone()),
                None => _ = c.shell.lent.remove(a.split('=').next().unwrap_or(a)),
            }
        }
        let map = if aliases { &mut c.shell.aliases } else { &mut c.shell.vars };
        let problem = match (name, a.split_once('=')) {
            ("alias" | "export", Some((n, v))) => {
                let good =
                    if aliases { !n.is_empty() && !n.contains(|c: char| c.is_whitespace() || "'\"\\$/|&;<>".contains(c)) } else { is_name_of_variable(n) };
                if good {
                    map.insert(n.into(), v.into());
                    continue;
                }
                format!("{name}: '{n}' cannot be a name")
            }
            ("unalias" | "unset", _) => match map.remove(a) {
                None if aliases => format!("unalias: {a}: no such alias"),
                _ => continue,
            },
            // Every variable is kept already.
            ("export", None) => continue,
            _ => match map.get(a) {
                Some(v) => {
                    let l = show(a, v);
                    c.out.line(&l);
                    continue;
                }
                None => format!("alias: {a}: no such alias"),
            },
        };
        status = c.fail(&problem);
    }
    status
}

fn tell_type(name: &str, c: &mut Context) -> i32 {
    let text = if let Some(v) = c.shell.aliases.get(name) {
        format!("{name} is short for: {v}")
    } else if NAMES.contains(&name) {
        format!("{name} is a part of the terminal")
    } else if let Some(p) = program_path(name) {
        format!("{name} is {p}")
    } else if let Some(p) = basic::script(name, &c.shell.folder) {
        format!("{name} is {p}, a script that basic runs")
    } else {
        return c.fail(&format!("type: {name}: not found"));
    };
    c.out.line(&text);
    0
}

/// Where the system finds a program that is called without its folder.
pub fn program_path(name: &str) -> Option<String> {
    [format!("/sys/apps/{name}"), format!("/home/apps/{name}"), format!("/home/apps/{name}.oapp")].into_iter().find(|p| rt::fs::exists(p))
}

fn files(name: &str, rest: &[String], c: &mut Context) -> i32 {
    let known = match name {
        "ls" => "la1h",
        "ln" => "sf",
        "mkdir" => "p",
        "rm" => "rRf",
        "cp" => "rRa",
        "mv" => "f",
        "cat" => "",
        // Their texts may begin with a sign.
        "write" => return write(rest, c),
        _ => "",
    };
    let (options, names) = match flags(rest, known) {
        Ok(f) => f,
        Err(e) => {
            c.fail(&format!("{name}: {e}"));
            return 2;
        }
    };
    let has = |o: char| options.contains(o);
    let mut status = 0;
    match name {
        "ls" => {
            let several = names.len() > 1;
            for n in if names.is_empty() { &["."][..] } else { &names } {
                if several {
                    c.out.styled(&format!("{n}:"), TITLE);
                }
                status = list(&c.shell.path(n), has('l'), has('a'), has('1'), c).max(status);
            }
        }
        "ln" => {
            // The target is stored as it was written.
            let (true, [target, link]) = (has('s'), names.as_slice()) else {
                return c.usage("ln -s <target> <link>");
            };
            let mut l = c.shell.path(link);
            if rt::fs::stat(&l).is_ok_and(|s| s.is_dir != 0) {
                l = rt::fs::join(&l, target.trim_end_matches('/').rsplit('/').next().unwrap_or(target));
            }
            if has('f') && rt::fs::lstat(&l).is_ok_and(|s| s.is_link != 0) {
                let _ = rt::fs::remove(&l);
            }
            match rt::fs::symlink(target, &l) {
                Ok(()) => rt::println!("terminal: ln {} -> {}: ok", l, target),
                Err(e) => {
                    rt::println!("terminal: ln {} -> {}: {}", l, target, why(e));
                    status = c.fail(&format!("ln: {l}: {}", why(e)));
                }
            }
        }
        "readlink" => {
            if names.is_empty() {
                return c.usage("readlink <link>");
            }
            for n in names {
                let l = c.shell.path(n);
                match rt::fs::read_link(&l) {
                    Ok(target) => c.out.line(&target),
                    Err(e) => status = c.fail(&format!("readlink: {l}: {}", why(e))),
                }
            }
        }
        "cat" => {
            for n in if names.is_empty() { &["-"][..] } else { &names } {
                status = print_file(n, c).max(status);
            }
        }
        _ if names.is_empty() => {
            return c.usage(match name {
                "touch" => "touch <file>…",
                "mkdir" => "mkdir [-p] <folder>…",
                "rm" => "rm [-r] [-f] <file>…",
                "mv" => "mv <from>… <to>",
                _ => "cp <from>… <to>",
            });
        }
        "touch" => {
            for n in names {
                let p = c.shell.path(n);
                if !rt::fs::exists(&p)
                    && let Err(e) = rt::fs::write(&p, b"")
                {
                    status = c.fail(&format!("touch: {p}: {}", why(e)));
                }
            }
        }
        "mkdir" => {
            for n in names {
                let p = c.shell.path(n);
                let mut r = Ok(());
                if has('p') {
                    for (i, _) in p.match_indices('/').skip(1) {
                        if !rt::fs::exists(&p[..i]) {
                            r = r.and(rt::fs::mkdir(&p[..i]));
                        }
                    }
                    if rt::fs::stat(&p).is_ok_and(|s| s.is_dir != 0) {
                        continue;
                    }
                }
                if let Err(e) = r.and_then(|()| rt::fs::mkdir(&p)) {
                    status = c.fail(&format!("mkdir: {p}: {}", why(e)));
                }
            }
        }
        "rm" => {
            for n in names {
                let p = c.shell.path(n);
                if p == "/" {
                    status = c.fail("rm: /: this is the whole system");
                    continue;
                }
                let r = if has('r') || has('R') { rt::fs::remove_all(&p) } else { rt::fs::remove(&p) };
                if let Err(e) = r.or_else(|e| if e == -err::ENOENT && has('f') { Ok(()) } else { Err(e) }) {
                    let folder = !has('r') && rt::fs::lstat(&p).is_ok_and(|s| s.is_dir != 0);
                    let how = if folder { " (delete -r takes a folder with all that is in it)" } else { "" };
                    status = c.fail(&format!("delete: {p}: {}{how}", why(e)));
                }
            }
        }
        _ => status = transfer(name, &names, c),
    }
    status
}

fn write(rest: &[String], c: &mut Context) -> i32 {
    let Some((file, text)) = rest.split_first() else {
        return c.usage("write <file> <text>");
    };
    let p = c.shell.path(file);
    match rt::fs::write(&p, (text.join(" ") + "\n").as_bytes()) {
        Ok(()) => 0,
        Err(e) => c.fail(&format!("write: {}", why(e))),
    }
}

/// `mv` and `cp`.
fn transfer(name: &str, names: &[&str], c: &mut Context) -> i32 {
    let [sources @ .., to] = names else { return 2 };
    if sources.is_empty() {
        return c.usage(&format!("{name} <from>… <to>"));
    }
    let to = c.shell.path(to);
    let into = rt::fs::stat(&to).is_ok_and(|s| s.is_dir != 0);
    if sources.len() > 1 && !into {
        return c.fail(&format!("{name}: {to}: not a directory"));
    }
    let mut status = 0;
    for from in sources {
        let from = c.shell.path(from);
        let to = if into { rt::fs::join(&to, from.rsplit('/').next().unwrap_or_default()) } else { to.clone() };
        // A file copied over itself would be empty, and a folder into itself has no end.
        if from == to {
            status = c.fail(&format!("{name}: {from}: this is the same file"));
            continue;
        }
        if to.strip_prefix(&from).is_some_and(|r| r.starts_with('/')) {
            status = c.fail(&format!("{name}: {from}: cannot go into itself"));
            continue;
        }
        let r = if name == "cp" {
            rt::fs::copy(&from, &to)
        } else {
            rt::fs::rename(&from, &to).or_else(|e| if e == -err::EXDEV { rt::fs::copy(&from, &to).and_then(|()| rt::fs::remove_all(&from)) } else { Err(e) })
        };
        if let Err(e) = r {
            status = c.fail(&format!("{name}: {from}: {}", why(e)));
        }
    }
    status
}

fn print_file(name: &str, c: &mut Context) -> i32 {
    let input = c.input.clone();
    let opened;
    let path = c.shell.path(name);
    let fd = match (name, &input) {
        ("-", Stream::File(f)) => f.0,
        ("-", Stream::Terminal) => return 0,
        _ => match rt::fs::File::open_read(&path) {
            Ok(f) => {
                opened = f;
                opened.fd()
            }
            Err(e) => return c.fail(&format!("cat: {path}: {}", why(e))),
        },
    };
    let mut buf = vec![0u8; 32 * 1024];
    let mut last = b'\n';
    while !c.stopped() {
        match rt::fs::read_fd(fd, &mut buf) {
            Ok(0) => break,
            Ok(n) => {
                last = buf[n - 1];
                c.out.bytes(&buf[..n]);
            }
            Err(e) if e == -err::EINTR => {}
            Err(e) => return c.fail(&format!("cat: {path}: {}", why(e))),
        }
    }
    if c.out.is_screen() && last != b'\n' {
        c.out.bytes(b"\n");
    }
    0
}

fn list(path: &str, long: bool, hidden: bool, names_only: bool, c: &mut Context) -> i32 {
    let single = match rt::fs::lstat(path) {
        Ok(s) if s.is_dir == 0 && s.is_link == 0 => true,
        Ok(_) => false,
        Err(e) => return c.fail(&format!("ls: {path}: {}", why(e))),
    };
    let (folder, only) = if single { path.rsplit_once('/').unwrap_or(("", path)) } else { (path, "") };
    let folder = if folder.is_empty() { "/" } else { folder };
    let mut all = match rt::fs::read_dir(folder) {
        Ok(v) => v,
        Err(e) => return c.fail(&format!("ls: {path}: {}", why(e))),
    };
    all.retain(|e| if single { e.name() == only } else { hidden || !e.name().starts_with('.') });
    all.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.name().cmp(b.name())));
    let mut owners: Vec<(u32, String)> = Vec::new();
    let mut owner = |uid: u32| -> String {
        if let Some((_, n)) = owners.iter().find(|(u, _)| *u == uid) {
            return n.clone();
        }
        let n = rt::user::name_of(uid).unwrap_or_else(|_| uid.to_string());
        owners.push((uid, n.clone()));
        n
    };
    let group = |gid: u32| rt::user::group_name(gid).unwrap_or_else(|_| gid.to_string());
    // Other programs want names, people want to know more.
    let short = !long && (names_only || !c.out.is_screen());
    // A narrow window has less room for the names.
    let wide = c.session.size().0.saturating_sub(15).clamp(8, 36);
    for e in all {
        if c.stopped() {
            break;
        }
        let name = e.name();
        if short {
            c.out.line(name);
            continue;
        }
        let full = rt::fs::join(folder, name);
        let link = rt::fs::lstat(&full).ok().filter(|s| s.is_link != 0);
        let target = if link.is_some() { format!("{name} -> {}", rt::fs::read_link(&full).unwrap_or_default()) } else { name.to_owned() };
        if long {
            let Ok(s) = rt::fs::lstat(&full) else { continue };
            let mode = rt::user::mode_string(s.mode, s.is_dir != 0);
            let mode = if link.is_some() { format!("l{}", mode.get(1..).unwrap_or_default()) } else { mode };
            let size = if s.is_dir != 0 { "-".into() } else { alovira::files::size(s.size) };
            c.out.line(&format!("  {mode} {:<8} {:<8} {size:>10}  {target}", owner(s.uid), group(s.gid)));
        } else if link.is_some() {
            c.out.styled(&format!("  {target}"), DIM);
        } else if e.is_dir != 0 {
            c.out.styled(&format!("  {} <dir>", pad(&format!("{name}/"), wide)), FOLDER);
        } else {
            c.out.line(&format!("  {} {:>10}", pad(name, wide), alovira::files::size(e.size)));
        }
    }
    0
}

/// Fills a text up with blanks. Thai signs above others take no room.
fn pad(s: &str, to: usize) -> String {
    let have = crate::screen::columns(s);
    format!("{s}{}", " ".repeat(to.saturating_sub(have)))
}

fn open(name: &str, c: &mut Context) -> i32 {
    if name.starts_with("http://") || name.starts_with("https://") {
        return match rt::proc::spawn("browser", &[name]) {
            Ok(_) => 0,
            Err(e) => c.fail(&format!("open: {name}: {}", why(e))),
        };
    }
    let p = c.shell.path(name);
    let is_folder = match rt::fs::stat(&p) {
        Ok(s) => s.is_dir != 0,
        Err(e) => return c.fail(&format!("open: {p}: {}", why(e))),
    };
    if if is_folder { rt::proc::spawn("files", &[&p]).is_ok() } else { alovira::files::open(&p) } {
        c.out.styled(&format!("opened {p}"), GOOD);
        0
    } else {
        c.fail(&format!("open: {p}: no program can open it"))
    }
}

/// A signal given as a number (`9`) or a name (`KILL`, `SIGKILL`, `kill`).
fn parse_signal(s: &str) -> Option<u32> {
    if let Ok(n) = s.parse::<u32>() {
        return (1..=sig::MAX).contains(&n).then_some(n);
    }
    let up = s.to_ascii_uppercase();
    let name = up.strip_prefix("SIG").unwrap_or(&up);
    (1..=sig::MAX).find(|&n| sig::name(n) != "signal" && &sig::name(n)[3..] == name)
}

fn kill(rest: &[String], c: &mut Context) -> i32 {
    let (s, pids) = match rest.first().and_then(|a| a.strip_prefix('-')) {
        Some(name) => match parse_signal(name) {
            Some(s) => (s, &rest[1..]),
            None => return c.fail(&format!("kill: unknown signal '{name}'")),
        },
        None => (sig::TERM, rest),
    };
    if pids.is_empty() {
        return c.usage("stop <name or number>...");
    }
    let mut status = 0;
    let mut wanted = Vec::new();
    for a in pids {
        let of_name: Vec<u32> = match a.parse() {
            Ok(pid) => vec![pid],
            Err(_) => rt::proc::ps().iter().filter(|p| p.name() == a).map(|p| p.pid).collect(),
        };
        if of_name.is_empty() {
            status = c.fail(&format!("stop: no program is called '{a}' ('programs' lists them)"));
        }
        wanted.extend(of_name);
    }
    for pid in wanted {
        match rt::signal::send(pid, s) {
            Ok(()) => {
                rt::println!("terminal: kill {} {}: ok", sig::name(s), pid);
                c.out.styled(&format!("sent {} to {pid}", sig::name(s)), GOOD);
            }
            Err(e) => {
                rt::println!("terminal: kill {} {}: {}", sig::name(s), pid, why(e));
                status = c.fail(&format!("kill: {pid}: {}", why(e)));
            }
        }
    }
    status
}

/// The text in a field of the system that is filled up with zeros.
fn field(b: &[u8]) -> String {
    String::from_utf8_lossy(b).trim_end_matches('\0').to_owned()
}

/// Commands that only tell about the system.
fn tell(name: &str, c: &mut Context) -> i32 {
    match name {
        "ps" => {
            c.out.styled(&format!("{:>5} {:>5} {:<16} {:>4} {:>8} {:>9} {:<7}", "PID", "PPID", "NAME", "CPU", "MEM", "TIME", "STATE"), TITLE);
            for p in rt::proc::ps() {
                let state = ["running", "ready", "sleep", "exiting"].get(p.state as usize).copied().unwrap_or("?");
                c.out.line(&format!("{:>5} {:>5} {:<16} {:>4} {:>6}KB {:>7}ms {:<7}", p.pid, p.ppid, p.name(), p.cpu, p.mem_kb, p.cpu_ms, state));
            }
        }
        "mem" => {
            let i = rt::sysinfo();
            let used = i.total_mem.saturating_sub(i.free_mem);
            c.out.line(&format!("Memory: {} MB used / {} MB total ({} MB free)", used >> 20, i.total_mem >> 20, i.free_mem >> 20));
            c.out.line(&format!("Kernel heap in use: {} KB", i.kernel_heap >> 10));
            let part = (used * 40 / i.total_mem.max(1)).min(40) as usize;
            c.out.line(&format!("[{}{}]", "#".repeat(part), ".".repeat(40 - part)));
        }
        "uptime" => {
            let s = rt::time::uptime_ms() / 1000;
            c.out.line(&format!("up {}h {}m {}s, {} processes", s / 3600, s / 60 % 60, s % 60, rt::proc::ps().len()));
        }
        "uname" => {
            let i = rt::sysinfo();
            c.out.line(&format!("{} {} ({} CPUs)", field(&i.version), if i.arch == 1 { "x86_64" } else { "aarch64" }, i.ncpu));
        }
        "power" => {
            let p = rt::power_info();
            if p.objects == 0 {
                c.out.line("power: no ACPI tables (power button, battery and lid unknown)");
                return 0;
            }
            let battery = match (p.batteries, p.percent, p.battery_state) {
                (0, _, _) => "no battery".to_owned(),
                (_, 255, _) => "battery (charge unknown)".into(),
                (_, percent, s) => format!("battery {percent}%{}", ["", ", charging", ", discharging"][s.min(2) as usize]),
            };
            let ac = ["", ", AC adapter plugged in", ", AC adapter unplugged"][p.ac.min(2) as usize];
            let lid = ["", ", lid open", ", lid closed"][p.lid.min(2) as usize];
            let button = if p.power_button != 0 { "power button shuts down" } else { "no power button" };
            c.out.line(&format!("power: {battery}{ac}{lid}; {button} ({} ACPI objects)", p.objects));
            rt::println!("terminal: power: {} objects, button {}, batteries {}", p.objects, p.power_button, p.batteries);
        }
        "date" => {
            let (y, mo, d, h, mi, s) = rt::time::civil(rt::time::local_secs());
            let tz = rt::config_get(config::TZ_OFFSET);
            c.out.line(&format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02} UTC{:+}:{:02}", tz / 60, (tz % 60).abs()));
        }
        "dmesg" => {
            let log = rt::dmesg();
            let lines: Vec<&str> = log.lines().collect();
            let style = if c.out.is_screen() { DIM } else { PLAIN };
            for l in &lines[lines.len().saturating_sub(400)..] {
                c.out.styled(l, style);
            }
        }
        "df" => {
            c.out.styled(&format!("{:<10} {:<12} TYPE", "MOUNT", "DEVICE"), TITLE);
            for l in rt::fs::mounts().lines() {
                if let [place, device, kind] = l.split_whitespace().collect::<Vec<_>>().as_slice() {
                    c.out.line(&format!("{place:<10} {device:<12} {kind}"));
                }
            }
        }
        _ => return tell_network(c),
    }
    0
}

fn tell_network(c: &mut Context) -> i32 {
    let i = rt::net::info();
    if i.up == 0 {
        return c.fail("network: no network card");
    }
    let mac: Vec<String> = i.mac.iter().take(6).map(|b| format!("{b:02x}")).collect();
    c.out.line(&format!("interface: {} mac {}", field(&i.driver), mac.join(":")));
    if i.has_ip != 0 {
        c.out.line(&format!("address:   {}/{}", rt::net::fmt_ip(i.ip), i.prefix));
        c.out.line(&format!("gateway:   {}", rt::net::fmt_ip(i.gateway)));
        c.out.line(&format!("dns:       {}", rt::net::fmt_ip(i.dns)));
    } else {
        c.out.line("address:   (waiting for DHCP)");
    }
    c.out.line(&format!("packets:   rx {} tx {}", i.rx_packets, i.tx_packets));
    let i6 = rt::net::info6();
    for n in 0..(i6.count as usize).min(i6.addrs.len()) {
        c.out.line(&format!("inet6:     {}/{}", rt::net::fmt_ip6(i6.addrs[n]), i6.prefix[n]));
    }
    if i6.flags & abi::NET6_ROUTER != 0 {
        c.out.line(&format!("router6:   {}", rt::net::fmt_ip6(i6.router)));
    }
    0
}

/// How long an answer may take. The network asks for the address of one neighbour a second, so the
/// first ping can wait that long before it goes out.
const PING_WAIT_MS: u64 = 4000;

fn ping(name: &str, rest: &[String], c: &mut Context) -> i32 {
    let Some(host) = rest.first().cloned() else {
        return c.usage(&format!("{name} <host> [count]"));
    };
    let count: u16 = match rest.get(1).map(|n| n.parse()) {
        None => 4,
        Some(Ok(n)) => n,
        Some(Err(_)) => return c.usage(&format!("{name} <host> [count]")),
    };
    let six = name == "ping6";
    let count = if six { count.min(100) } else { count };
    let wanted = host.clone();
    let found = patiently(c, move || if six { rt::net::resolve_any(&wanted) } else { rt::net::resolve(&wanted).map(rt::net::Addr::V4) });
    let to = match found {
        None => return STOPPED,
        Some(Ok(rt::net::Addr::V4(_))) if six => return c.fail(&format!("ping6: {host}: no IPv6 address")),
        Some(Ok(a)) => a,
        Some(Err(e)) => return c.fail(&format!("{name}: {host}: {}", why(e))),
    };
    let shown = match to {
        rt::net::Addr::V4(ip) => rt::net::fmt_ip(ip),
        rt::net::Addr::V6(ip) => rt::net::fmt_ip6(ip),
    };
    c.out.line(&format!("{} {host} ({shown})", if six { "PING6" } else { "PING" }));
    let (mut sent, mut received) = (0, 0);
    for seq in 0..count {
        let began = std::time::Instant::now();
        let answer = patiently(c, move || match to {
            rt::net::Addr::V4(ip) => rt::net::ping(ip, seq, PING_WAIT_MS),
            rt::net::Addr::V6(ip) => rt::net::ping6(ip, seq, PING_WAIT_MS),
        });
        let Some(answer) = answer else { break };
        sent += 1;
        match answer {
            Ok(us) => {
                received += 1;
                c.out.line(&format!("reply from {shown}: seq={seq} time={}.{:03} ms", us / 1000, us % 1000));
            }
            Err(e) => _ = c.fail(&format!("seq={seq}: {}", why(e))),
        }
        c.out.flush();
        // One in a second, but Ctrl+C ends it at once.
        while seq + 1 < count && !c.stopped() && began.elapsed() < Duration::from_secs(1) {
            std::thread::sleep(Duration::from_millis(30));
        }
        if c.stopped() {
            break;
        }
    }
    if !six {
        rt::println!("terminal: ping {}: {} sent, {} received", host, sent, received);
    }
    c.out.styled(&format!("--- {host} {name} statistics: {sent} sent, {received} received ---"), TITLE);
    if c.session.stopped() { STOPPED } else { i32::from(received == 0) }
}

fn http(rest: &[String], c: &mut Context) -> i32 {
    let url = if rest.first().is_some_and(|a| a == "get") { rest.get(1) } else { rest.first() };
    let Some(url) = url.cloned() else {
        return c.usage("http get <url>");
    };
    // Only people want to read about the connection, a file or a program just gets the page.
    let screen = c.out.is_screen();
    if screen {
        c.out.styled(&format!("GET {url}"), DIM);
    }
    // Certificates may have been added to /home/certs since the last request.
    rt::net::tls_reload_trust();
    let wanted = url.clone();
    let r = match patiently(c, move || rt::http::get(&wanted)) {
        None => return STOPPED,
        Some(Err(e)) => {
            rt::println!("terminal: http: {}: {}", url, e);
            return c.fail(&format!("http: {e}"));
        }
        Some(Ok(r)) => r,
    };
    rt::println!("terminal: http: {} -> {} {} bytes, {}", r.url, r.status, r.body.len(), r.secure.map(|i| i.version).unwrap_or("not secure"));
    let status = i32::from(r.status >= 400);
    if !screen {
        c.out.bytes(&r.body);
        return status;
    }
    if r.url != url {
        c.out.styled(&format!("-> {}", r.url), DIM);
    }
    match r.secure {
        Some(i) => c.out.styled(&format!("secure: {}, {}, certificate verified", i.version, i.suite), GOOD),
        None => c.out.styled("not secure (plain HTTP)", DIM),
    }
    c.out.styled(r.head.lines().next().unwrap_or_default(), if r.status < 400 { GOOD } else { ERROR });
    let text = String::from_utf8_lossy(&r.body);
    let lines = text.lines().count();
    for l in text.lines().take(200) {
        // Not as control codes: the page comes from anywhere.
        c.session.print(&format!("{l}\n"), PLAIN);
    }
    if lines > 200 {
        c.out.styled(&format!("... ({} more lines, {} bytes total)", lines - 200, r.body.len()), DIM);
    }
    status
}

/// Reads `800x600`.
fn parse_size(s: &str) -> Option<(i64, i64)> {
    let (w, h) = s.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

fn resolution(first: Option<&str>, c: &mut Context) -> i32 {
    let Some(arg) = first else {
        let now = rt::config_get(config::RESOLUTION);
        c.out.line(&format!("{}x{}", now >> 16, now & 0xffff));
        return 0;
    };
    let Some((w, h)) = parse_size(arg) else {
        return c.usage("res <width>x<height>, e.g. res 1024x768");
    };
    // A number that does not fit its half would become another size.
    let fits = (0..=0xffff).contains(&h) && (0..=0x7fff_ffff).contains(&w);
    let r = if fits { rt::config_set(config::RESOLUTION, (w << 16) | h) } else { Err(-err::EINVAL) };
    match r {
        Ok(()) => {
            rt::println!("terminal: res {}x{}: ok", w, h);
            c.out.line(&format!("resolution set to {w}x{h}"));
            0
        }
        Err(e) => {
            rt::println!("terminal: res {}x{}: refused", w, h);
            c.fail(&format!("res: {w}x{h}: {}", why(e)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_finds_every_name_of_a_line() {
        let how = |name: &str| lines_about(name).map(|l| l.0).collect::<Vec<_>>();
        assert_eq!(how("chown"), how("chmod"));
        assert_eq!(how("ping6"), how("ip"));
        assert!(COMMANDS.iter().all(|(_, does)| !does.is_empty()));
        assert!(how("dir").is_empty() && how("").is_empty());
        assert!(["cd", "pwd", "whoami", "mem", "unset", "reboot", "man", "logout"].iter().all(|n| how(n).len() == 1));
    }

    fn words(s: &str) -> Vec<String> {
        s.split(' ').map(str::to_owned).collect()
    }

    #[test]
    fn signals_have_names_and_numbers() {
        assert_eq!(["9", "KILL", "SIGKILL", "kill", "sigterm"].map(parse_signal), [Some(9), Some(9), Some(9), Some(9), Some(15)]);
        assert_eq!(["0", "32", "NONE", "", "SIG", "signal"].map(parse_signal), [None; 6]);
    }

    #[test]
    fn options_are_split_from_names() {
        assert_eq!(flags(&words("-la x -a"), "la"), Ok(("laa".into(), vec!["x"])));
        assert_eq!(flags(&words("-r -- -x -"), "r"), Ok(("r".into(), vec!["-x", "-"])));
        assert_eq!(flags(&words("-q"), "r"), Err("unknown option -q".into()));
    }

    #[test]
    fn sizes_are_read() {
        assert_eq!(parse_size("1024x768"), Some((1024, 768)));
        assert_eq!(parse_size("-5x-5"), Some((-5, -5)), "the system refuses it");
        assert_eq!(["", "x", "1024", "ax5", "5x"].map(parse_size), [None; 5]);
    }

    #[test]
    fn names_are_filled_up() {
        assert_eq!(pad("ab", 4), "ab  ");
        assert_eq!(pad("ที่นี่", 4), "ที่นี่  ");
        assert_eq!(pad("abcdef", 4), "abcdef");
    }

    #[test]
    fn the_shell_knows_its_own() {
        assert!(is_own(&words("cd /"), &Stream::Terminal));
        assert!(is_own(&words("cat x"), &Stream::Terminal));
        assert!(!is_own(&words("cat"), &Stream::Terminal), "a program reads what is typed");
        assert!(!is_own(&words("cat -"), &Stream::Terminal));
        assert!(!is_own(&words("grep x"), &Stream::Terminal));
    }
}
