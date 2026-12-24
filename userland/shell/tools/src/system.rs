//! Tools about programs, the network and the shell.

use crate::tool::{Ended, Options, Out, Stop, line, misuse, run, say, tell};
use std::io::{BufRead, Write};
use std::path::Path;
use std::process::Command;

/// `true`
pub fn succeed() {}

/// `false`
pub fn fail() {
    std::process::exit(1);
}

pub fn sleep() {
    run("sleep", "sleep time…\nWaits: 5, 0.5, 2m, 1h or 1d", "", |o, _| {
        std::thread::sleep(how_long(&o.rest)?);
        Ok(0)
    });
}

fn how_long(all: &[String]) -> Result<std::time::Duration, Stop> {
    if all.is_empty() {
        return misuse("how long? Try sleep --help");
    }
    let mut sum = 0.0;
    for a in all {
        let (n, unit) = match a.char_indices().last() {
            Some((i, 's')) => (&a[..i], 1.0),
            Some((i, 'm')) => (&a[..i], 60.0),
            Some((i, 'h')) => (&a[..i], 3600.0),
            Some((i, 'd')) => (&a[..i], 86400.0),
            _ => (a.as_str(), 1.0),
        };
        sum += n.parse::<f64>().ok().filter(|n| *n >= 0.0).map_or_else(|| misuse(format!("'{a}' is no time")), |n| Ok(n * unit))?;
    }
    std::time::Duration::try_from_secs_f64(sum).or_else(|_| misuse("this is too long"))
}

/// Starts a program with `how`. A command of the terminal itself is no program: the terminal runs it
/// then without a window, and ends with 127 if it does not know it either.
pub fn begin<T>(args: &[String], how: impl Fn(&mut Command) -> std::io::Result<T>) -> Result<T, (String, i32)> {
    let name = &args[0];
    let mut r = how(Command::new(name).args(&args[1..]));
    if !name.contains('/') && r.as_ref().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        r = how(Command::new("terminal").arg("--do").args(args));
    }
    r.map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { (format!("{name}: command not found"), 127) } else { (format!("{name}: {e}"), 126) })
}

/// Starts a program and waits for it.
fn start(args: &[String]) -> Result<i32, (String, i32)> {
    match begin(args, Command::status)?.code().unwrap_or(128) {
        127 => Err((format!("{}: command not found", args[0]), 127)),
        code => Ok(code),
    }
}

const ENV: &str = "env [-i] [-u name] [NAME=value…] [program [argument…]]
Lists the variables, or starts a program with others.
  Without arguments the terminal answers itself and lists its own variables.";

pub fn env() {
    run("env", ENV, "+iu:", |o, out| env_with(&o, std::env::vars().collect(), out));
}

fn env_with(o: &Options, all: std::collections::BTreeMap<String, String>, out: Out) -> Ended {
    let split = o.rest.iter().position(|a| a.find('=').is_none_or(|i| i == 0)).unwrap_or(o.rest.len());
    let (new, program) = o.rest.split_at(split);
    let new: Vec<(&str, &str)> = new.iter().filter_map(|a| a.split_once('=')).collect();
    if program.is_empty() {
        let mut all = if o.has('i') { std::collections::BTreeMap::new() } else { all };
        o.all('u').for_each(|n| _ = all.remove(n));
        all.extend(new.iter().map(|(n, v)| ((*n).to_owned(), (*v).to_owned())));
        for (n, v) in all {
            writeln!(out, "{n}={v}")?;
        }
        return Ok(0);
    }
    let r = begin(program, |c| {
        if o.has('i') {
            c.env_clear();
        }
        o.all('u').for_each(|n| _ = c.env_remove(n));
        c.envs(new.iter().copied()).status()
    });
    match r.map(|s| s.code().unwrap_or(128)) {
        Ok(127) => Err(Stop::Say(format!("{}: command not found", program[0]), 127)),
        Ok(code) => Ok(code),
        Err((t, c)) => Err(Stop::Say(t, c)),
    }
}

/// `beep`: the speaker of a PC, which sounds without a sound card.
pub fn beep() {
    run("beep", "beep [-f hertz] [-l milliseconds]\nSounds a tone on the speaker of the computer (750 Hz, 200 ms), if it has one.", "f:l:", |o, _| {
        let (hz, ms) = (o.number('f', 750u32)?, o.number('l', 200u32)?);
        match std::fs::OpenOptions::new().write(true).open("/dev/speaker") {
            Ok(mut f) => f.write_all(format!("{hz} {ms}").as_bytes())?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return say("this computer has no speaker of its own"),
            Err(e) => return Err(e.into()),
        }
        Ok(0)
    });
}

const CONTAIN: &str = "contain [-gn] [-r path]… [-w path]… program [argument…]
Starts a program in a sandbox: it reaches only the system's own files, itself and what is said here.
  -r it may read this file or folder   -w it may change it too
  -n it may use the network   -g it may open windows and play sound";

pub fn contain() {
    run("contain", CONTAIN, "+gnr:w:", |o, _| {
        let Some(name) = o.rest.first() else { return misuse("which program? Try contain --help") };
        let full = |p: &str| std::path::absolute(p).map(|p| p.to_string_lossy().into_owned());
        let mut rules = String::from("r /sys\nr /proc\nw /dev\n");
        if let Some(own) = found(name) {
            rules += &format!("r {}\n", full(&own)?);
        }
        for (kind, paths) in [('r', o.all('r')), ('w', o.all('w'))] {
            for p in paths {
                // A link counts as what it leads to, which has to be there.
                let real = std::fs::canonicalize(p).or_else(|e| say(format!("{p}: {e}")))?;
                rules += &format!("{kind} {}\n", real.display());
            }
        }
        let allow = if o.has('n') { rt::abi::sandbox::NETWORK } else { 0 } | if o.has('g') { rt::abi::sandbox::WINDOWS } else { 0 };
        if let Err(e) = rt::proc::sandbox(&rules, allow) {
            return say(format!("no sandbox: {}", rt::abi::err::name(e)));
        }
        start(&o.rest).or_else(|(t, c)| Err(Stop::Say(t, c)))
    });
}

pub fn time() {
    run("time", "time program [argument…]\nStarts a program and tells how long it took.", "+", |o, _| {
        if o.rest.is_empty() {
            return misuse("which program? Try time --help");
        }
        let from = std::time::Instant::now();
        let r = start(&o.rest);
        let _ = writeln!(std::io::stderr(), "time: {:.3} s", from.elapsed().as_secs_f64());
        r.map_err(|(t, c)| Stop::Say(t, c))
    });
}

const XARGS: &str = "xargs [-0t] [-n count] [-I mark] [program [argument…]]
Starts a program with the words of standard input as arguments (echo, if none is said).
  -n so many at once   -I {} one line at a time, in place of {}   -0 a zero byte ends each   -t tells the commands";

pub fn xargs() {
    run("xargs", XARGS, "+0trn:I:", |o, out| xargs_with(&o, &mut std::io::stdin().lock(), out, &mut start));
}

/// Words, with quotes and backslashes.
fn words(text: &str) -> Result<Vec<String>, Stop> {
    let (mut all, mut word, mut quote) = (Vec::new(), None::<String>, None);
    let mut signs = text.chars();
    while let Some(c) = signs.next() {
        match (quote, c) {
            (Some(q), c) if q == c => quote = None,
            (None, '\'' | '"') => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            (None, '\\') => word.get_or_insert_default().extend(signs.next()),
            (None, c) if c.is_whitespace() => all.extend(word.take()),
            (_, c) => word.get_or_insert_default().push(c),
        }
    }
    if quote.is_some() {
        return say("a quote is not closed (-0 takes quotes as they are)");
    }
    all.extend(word);
    Ok(all)
}

type Start<'a> = &'a mut dyn FnMut(&[String]) -> Result<i32, (String, i32)>;

fn xargs_with(o: &Options, from: &mut dyn BufRead, out: Out, start: Start) -> Ended {
    /// What one command gets at most: the system hands over a limited text.
    const MOST: usize = 3000;
    let most = o.number('n', usize::MAX)?.max(1);
    let mut all = Vec::new();
    let mut buf = Vec::new();
    if o.has('0') {
        while from.read_until(0, &mut buf)? > 0 {
            all.push(String::from_utf8_lossy(buf.strip_suffix(&[0]).unwrap_or(&buf)).into_owned());
            buf.clear();
        }
    } else if o.has('I') {
        while let Some(l) = line(from, &mut buf)? {
            all.extend(Some(String::from_utf8_lossy(l).trim_start().to_owned()).filter(|l| !l.is_empty()));
        }
    } else {
        from.read_to_end(&mut buf)?;
        all = words(&String::from_utf8_lossy(&buf))?;
    }
    let base = if o.rest.is_empty() { vec!["echo".to_owned()] } else { o.rest.clone() };
    let mut code = 0;
    let mut go = |args: Vec<String>| -> Result<(), Stop> {
        if o.has('t') {
            tell("xargs", &args.join(" "), 0);
        }
        if args[0] == "echo" {
            // `echo` belongs to the shell and is no program.
            writeln!(out, "{}", args[1..].join(" "))?;
            return Ok(());
        }
        match start(&args) {
            Ok(0) => Ok(()),
            Ok(_) => {
                code = 123;
                Ok(())
            }
            Err((t, c)) => Err(Stop::Say(t, c)),
        }
    };
    if let Some(mark) = o.value('I').filter(|m| !m.is_empty()) {
        for a in all {
            go(base.iter().map(|b| b.replace(mark, &a)).collect())?;
        }
        return Ok(code);
    }
    let mut all = all.into_iter().peekable();
    while all.peek().is_some() {
        let mut args = base.clone();
        let mut size: usize = args.iter().map(|a| a.len() + 1).sum();
        let mut n = 0;
        while n < most
            && let Some(a) = all.next_if(|a| n == 0 || size + a.len() < MOST)
        {
            size += a.len() + 1;
            args.push(a);
            n += 1;
        }
        go(args)?;
    }
    Ok(code)
}

pub fn test() {
    let help = "test expression\n  -e -f -d -s -L file: is there, a file, a folder, not empty, a link\n  -n -z text: not empty, empty     a = b   a != b\n  a -eq b   -ne -lt -le -gt -ge: numbers     ! not   -a and   -o or";
    run("test", help, "*", |mut o, _| {
        // Written as `[ … ]` it has an end.
        if o.rest.last().is_some_and(|l| l == "]") {
            o.rest.pop();
        }
        let words: Vec<&str> = o.rest.iter().map(String::as_str).collect();
        is_true(&words).map(|t| i32::from(!t))
    });
}

fn is_true(w: &[&str]) -> Result<bool, Stop> {
    let number = |s: &str| s.trim().parse::<i64>().or_else(|_| misuse(format!("'{s}' is no number")));
    match w {
        [] => Ok(false),
        [a] => Ok(!a.is_empty()),
        ["!", rest @ ..] if rest.len() < 4 => Ok(!is_true(rest)?),
        [op, a] => {
            let m = std::fs::metadata(a);
            Ok(match *op {
                "-n" => !a.is_empty(),
                "-z" => a.is_empty(),
                "-e" => m.is_ok(),
                "-f" => m.is_ok_and(|m| m.is_file()),
                "-d" => m.is_ok_and(|m| m.is_dir()),
                "-s" => m.is_ok_and(|m| m.len() > 0),
                "-L" | "-h" => std::fs::symlink_metadata(a).is_ok_and(|m| m.is_symlink()),
                op => return misuse(format!("{op} is not known. Try test --help")),
            })
        }
        [a, op, b] if !matches!(*op, "-a" | "-o") => Ok(match *op {
            "=" | "==" => a == b,
            "!=" => a != b,
            "-eq" => number(a)? == number(b)?,
            "-ne" => number(a)? != number(b)?,
            "-lt" => number(a)? < number(b)?,
            "-le" => number(a)? <= number(b)?,
            "-gt" => number(a)? > number(b)?,
            "-ge" => number(a)? >= number(b)?,
            op => return misuse(format!("{op} is not known. Try test --help")),
        }),
        // "Or" holds things together less than "and".
        _ => {
            for op in ["-o", "-a"] {
                if let Some(i) = w[1..w.len() - 1].iter().position(|x| *x == op) {
                    let (a, b) = (is_true(&w[..i + 1])?, is_true(&w[i + 2..])?);
                    return Ok(if op == "-o" { a || b } else { a && b });
                }
            }
            misuse("this expression is not clear. Try test --help")
        }
    }
}

pub fn printf() {
    run(
        "printf",
        "printf format [argument…]\nWrites text: %s text, %d number, %x %o other bases, %c character, %% a percent sign, \\n \\t \\\\\nWidths as in %-10s and %05d. The format is used again while arguments are left.",
        "*",
        printf_with,
    );
}

fn printf_with(o: Options, out: Out) -> Ended {
    let [format, args @ ..] = &o.rest[..] else { return misuse("which format? Try printf --help") };
    let mut args = args.iter();
    let mut code = 0;
    loop {
        let left = args.len();
        let mut signs = format.chars().peekable();
        while let Some(c) = signs.next() {
            match c {
                '\\' => {
                    let c = match signs.next() {
                        Some('n') => '\n',
                        Some('t') => '\t',
                        Some('r') => '\r',
                        Some('e') => '\x1b',
                        Some('0') => '\0',
                        c => c.unwrap_or('\\'),
                    };
                    write!(out, "{c}")?;
                }
                '%' if signs.next_if_eq(&'%').is_some() => write!(out, "%")?,
                '%' => {
                    let (left, zero) = (signs.next_if_eq(&'-').is_some(), signs.next_if_eq(&'0').is_some());
                    let mut width = 0usize;
                    while let Some(d) = signs.peek().and_then(|c| c.to_digit(10)) {
                        width = (width * 10 + d as usize).min(4096);
                        signs.next();
                    }
                    let kind = signs.next();
                    let a = args.next().map_or("", String::as_str);
                    let mut number = || {
                        a.parse::<i64>().unwrap_or_else(|_| {
                            if !a.is_empty() {
                                code = tell("printf", &format!("'{a}' is no number"), 1);
                            }
                            0
                        })
                    };
                    let text = match kind {
                        Some('s') => a.to_owned(),
                        Some('c') => a.chars().take(1).collect(),
                        Some('d' | 'i' | 'u') => number().to_string(),
                        Some('x') => format!("{:x}", number()),
                        Some('X') => format!("{:X}", number()),
                        Some('o') => format!("{:o}", number()),
                        k => return say(format!("%{} is not known", k.map(String::from).unwrap_or_default())),
                    };
                    if left {
                        write!(out, "{text:<width$}")?;
                    } else if zero && kind != Some('s') {
                        let (minus, digits) = text.strip_prefix('-').map_or(("", text.as_str()), |d| ("-", d));
                        write!(out, "{minus}{digits:0>w$}", w = width.saturating_sub(minus.len()))?;
                    } else {
                        write!(out, "{text:>width$}")?;
                    }
                }
                c => write!(out, "{c}")?,
            }
        }
        // Without a place for them the arguments would never get less.
        if args.len() == 0 || args.len() == left {
            return Ok(code);
        }
    }
}

/// The largest file that is fetched.
const MOST: u64 = 4 << 30;

pub fn wget() {
    run("wget", "wget [-q] [-O file] address\nSaves a file from the web.\n  -O under this name; - is standard output   -q tells nothing", "qO:", |o, out| {
        let [url] = &o.rest[..] else { return misuse("which address? Try wget --help") };
        fetch("wget", url, Some(o.value('O').map_or_else(|| name_of(url), str::to_owned)).filter(|n| n != "-"), o.has('q'), true, out)
    });
}

pub fn curl() {
    let help = "curl [-sfLO] [-o file] address\nWrites what is at an address. It only gets things (GET) and follows if it moved.\n  -o into a file   -O under its own name   -s tells nothing   -f an error page is a failure";
    run("curl", help, "sfLSOo:", |o, out| {
        let [url] = &o.rest[..] else { return misuse("which address? Try curl --help") };
        let to = if o.has('O') { Some(name_of(url)) } else { o.value('o').map(str::to_owned) };
        fetch("curl", url, to, o.has('s'), o.has('f'), out)
    });
}

/// The name under which an address is saved.
fn name_of(url: &str) -> String {
    let path = url.split_once("://").map_or(url, |u| u.1).split(['?', '#']).next().unwrap_or("");
    let name = path.split_once('/').and_then(|p| p.1.rsplit('/').next()).unwrap_or("");
    if name.is_empty() || name == "." || name == ".." || name.contains('\\') { "index.html".into() } else { name.into() }
}

fn fetch(tool: &str, url: &str, to: Option<String>, quiet: bool, strict: bool, out: Out) -> Ended {
    let url = if url.contains("://") { url.to_owned() } else { format!("http://{url}") };
    // It becomes the file only when it is complete.
    let part = to.as_ref().map(|t| format!("{t}.part"));
    let mut file = match &part {
        Some(p) => Some(std::fs::File::create(p).or_else(|e| say(format!("{p}: {e}")))?),
        None => None,
    };
    let show = !quiet && to.is_some() && rt::pty::is_terminal(2);
    let (mut got, mut shown, mut wrote) = (0u64, std::time::Instant::now(), Ok(()));
    let r = rt::http::download(&url, MOST, &mut |piece, all| {
        got += piece.len() as u64;
        wrote = match &mut file {
            Some(f) => f.write_all(piece),
            None => out.write_all(piece),
        };
        if show && shown.elapsed().as_millis() > 200 {
            shown = std::time::Instant::now();
            let of = all.filter(|a| *a > 0).map_or(String::new(), |a| format!(" {}%", (got.min(a) as u128 * 100 / u128::from(a)) as u64));
            let _ = write!(std::io::stderr(), "\r\x1b[K{}{of}", crate::files::human(got));
        }
        wrote.is_ok()
    });
    if show {
        let _ = write!(std::io::stderr(), "\r\x1b[K");
    }
    drop(file);
    let done = match (wrote, r) {
        (Err(e), _) => Err(Stop::Io(e)),
        (_, Err(e)) => say(format!("{url}: {e}")),
        (_, Ok(status)) if strict && !(200..300).contains(&status) => Err(Stop::Say(format!("{url}: the server answered {status}"), 22)),
        _ => Ok(0),
    };
    if let (Some(p), Some(t)) = (part, to) {
        if done.is_err() {
            let _ = std::fs::remove_file(p);
        } else {
            std::fs::rename(p, &t)?;
            if !quiet {
                tell(tool, &format!("saved {} as {t}", crate::files::human(got)), 0);
            }
        }
    }
    done
}

pub fn which() {
    run("which", "which name…\nTells where programs are. Commands of the shell are not among them: `type` knows both.", "", |o, out| {
        if o.rest.is_empty() {
            return misuse("which name? Try which --help");
        }
        let mut code = 0;
        for n in &o.rest {
            match found(n) {
                Some(p) => writeln!(out, "{p}")?,
                None => code = tell("which", &format!("{n} is not there"), 1),
            }
        }
        Ok(code)
    });
}

pub fn whereis() {
    run("whereis", "whereis name…\nTells every place where a program of this name is.", "", |o, out| {
        if o.rest.is_empty() {
            return misuse("which name? Try whereis --help");
        }
        for n in &o.rest {
            let all: Vec<String> = places(n).into_iter().filter(|p| Path::new(p).is_file()).collect();
            writeln!(out, "{}", format!("{n}: {}", all.join(" ")).trim_end())?;
        }
        Ok(0)
    });
}

/// The file that starts under this name.
fn found(name: &str) -> Option<String> {
    let all = if name.contains('/') { vec![name.to_owned()] } else { places(name) };
    all.into_iter().find(|p| Path::new(p).is_file())
}

/// Where a program of this name can be, in the order in which the system looks.
fn places(name: &str) -> Vec<String> {
    let name = name.rsplit('/').next().unwrap_or(name);
    FOLDERS.iter().flat_map(|f| [format!("{f}/{name}"), format!("{f}/{name}.oapp")]).collect()
}

/// Where the system looks for programs.
const FOLDERS: [&str; 2] = ["/sys/apps", "/home/apps"];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::test::tried;

    #[test]
    fn times_are_read() {
        let of = |s: &str| how_long(&s.split(' ').map(str::to_owned).collect::<Vec<_>>()).map(|d| d.as_millis());
        assert_eq!(of("0.5").unwrap(), 500);
        assert_eq!(of("1m 2s").unwrap(), 62_000);
        for bad in ["-1", "x", "nan", "1e300", "", "m"] {
            assert!(of(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn expressions_are_true_or_not() {
        for (e, want) in [
            ("a = a", true),
            ("a != a", false),
            ("2 -lt 10", true),
            ("! -e /no/such", true),
            ("x", true),
            ("-n x -a 1 -gt 2", false),
            ("a = b -o 1 -eq 1", true),
            ("! a = b", true),
        ] {
            assert_eq!(is_true(&e.split(' ').collect::<Vec<_>>()).unwrap(), want, "{e}");
        }
        assert!(!is_true(&[]).unwrap() && !is_true(&[""]).unwrap() && is_true(&["-z", ""]).unwrap());
        assert!(is_true(&["a", "-lt", "1"]).is_err() && is_true(&["-y", "1"]).is_err() && is_true(&["a", "b", "c", "d"]).is_err());
    }

    #[test]
    fn printf_fills_in() {
        let p = |a: &[&str]| tried(a, "*", printf_with);
        assert_eq!(p(&["%s-%03d|%-4s|%4s|%x%%\\n", "a", "-7", "b", "c", "255"]).0, "a--07|b   |   c|ff%\n");
        assert_eq!(p(&["%s,", "a", "b"]).0, "a,b,");
        assert_eq!(p(&["hi", "a", "b"]).0, "hi");
        assert_eq!(p(&["%d", "x"]), ("0".into(), 1));
        assert_eq!((p(&["%y", "x"]).1, p(&["%"]).1, p(&[]).1), (1, 1, 2));
    }

    #[test]
    fn xargs_starts_programs() {
        let go = |a: &[&str], text: &str| {
            let mut seen = Vec::new();
            let r = tried(a, "+0trn:I:", |o, out| {
                xargs_with(&o, &mut text.as_bytes(), out, &mut |c| {
                    seen.push(c.join("|"));
                    Ok(0)
                })
            });
            (r.0, r.1, seen)
        };
        assert_eq!(go(&["rm", "-x"], "a 'b c'\nd\\ e").2, ["rm|-x|a|b c|d e"]);
        assert_eq!(go(&["-n2", "p"], "1 2 3").2, ["p|1|2", "p|3"]);
        assert_eq!(go(&["-I", "{}", "p", "x{}y"], "a b\nc\n").2, ["p|xa by", "p|xcy"]);
        assert_eq!(go(&["-0", "p"], "a b\0c'\0").2, ["p|a b|c'"]);
        assert_eq!(go(&[], "a  b").0, "a b\n");
        assert_eq!(go(&["p"], "").2, Vec::<String>::new());
        assert_eq!(go(&["p"], "'a").1, 1);
        assert!(go(&["p"], &"word ".repeat(2000)).2.len() > 1);
    }

    #[test]
    fn variables_are_listed() {
        let env = |a: &[&str]| tried(a, "+iu:", |o, out| env_with(&o, [("A".into(), "1".into()), ("B".into(), "2".into())].into(), out));
        assert_eq!(env(&[]).0, "A=1\nB=2\n");
        assert_eq!(env(&["-u", "A", "B=x=y", "C="]).0, "B=x=y\nC=\n");
        assert_eq!(env(&["-i", "D=4"]).0, "D=4\n");
        assert_eq!(env(&["no-such-program"]).1, 127);
    }

    #[test]
    fn programs_have_places() {
        assert_eq!(places("a"), ["/sys/apps/a", "/sys/apps/a.oapp", "/home/apps/a", "/home/apps/a.oapp"]);
        assert_eq!(places("/x/a")[0], "/sys/apps/a");
        let args = ["no-such-program".to_owned()];
        assert_eq!(begin(&args, |c| if c.get_program() == "terminal" { Ok(c.get_args().count()) } else { Err(std::io::ErrorKind::NotFound.into()) }), Ok(2));
        assert_eq!(begin(&["a/b".to_owned()], |_| Err::<(), _>(std::io::ErrorKind::NotFound.into())).unwrap_err().1, 127);
    }

    #[test]
    fn addresses_have_names() {
        for (u, n) in [("http://a.b/c/d.zip?x=1/2", "d.zip"), ("http://a.b", "index.html"), ("a.b/", "index.html"), ("http://a/..", "index.html")] {
            assert_eq!(name_of(u), n);
        }
    }
}
