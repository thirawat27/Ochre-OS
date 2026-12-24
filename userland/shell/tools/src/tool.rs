//! What all tools share: options, input, output and how they end.

use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Write};

pub type Out<'a> = &'a mut dyn Write;

/// Why a tool ends early: something to say, and its exit code.
#[derive(Debug)]
pub enum Stop {
    Io(io::Error),
    Say(String, i32),
}

impl From<io::Error> for Stop {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

pub type Ended = Result<i32, Stop>;

pub fn say<T>(text: impl Into<String>) -> Result<T, Stop> {
    Err(Stop::Say(text.into(), 1))
}

/// Wrong use, which most tools tell with 2.
pub fn misuse<T>(text: impl Into<String>) -> Result<T, Stop> {
    Err(Stop::Say(text.into(), 2))
}

/// The options that were given and the other arguments.
#[derive(Debug, Default)]
pub struct Options {
    given: Vec<(char, String)>,
    pub rest: Vec<String>,
}

impl Options {
    /// Reads options. `known` has their letters, with a `:` after those that need a value. With a `+`
    /// in front of it the first other argument ends them. After a space each come long names for
    /// letters: `sE: cert=E:` also takes `--cert file` and `--cert=file`.
    pub fn read(args: impl IntoIterator<Item = String>, known: &str) -> Result<Self, Stop> {
        let (first_ends, known) = known.strip_prefix('+').map_or((false, known), |k| (true, k));
        let (known, long) = known.split_once(' ').unwrap_or((known, ""));
        let mut o = Self::default();
        let mut args = args.into_iter();
        while let Some(a) = args.next() {
            if a == "--" {
                o.rest.extend(args);
                break;
            }
            if let Some(name) = a.strip_prefix("--") {
                let (name, inside) = name.split_once('=').map_or((name, None), |(n, v)| (n, Some(v.to_owned())));
                let letter = long.split(' ').filter_map(|l| l.split_once('=')).find(|l| l.0 == name).map(|l| l.1);
                let Some(c) = letter.and_then(|l| l.chars().next()) else { return misuse(format!("unknown option {a}")) };
                let value = match (letter.is_some_and(|l| l.ends_with(':')), inside) {
                    (true, inside) => inside.or_else(|| args.next()),
                    (false, None) => Some(String::new()),
                    (false, Some(_)) => return misuse(format!("option --{name} takes no value")),
                };
                let Some(value) = value else { return misuse(format!("option --{name} needs a value")) };
                o.given.push((c, value));
                continue;
            }
            let letters = match a.strip_prefix('-') {
                Some(l) if !l.is_empty() => l,
                _ => {
                    o.rest.push(a);
                    if first_ends {
                        o.rest.extend(args);
                        break;
                    }
                    continue;
                }
            };
            let mut at = letters.char_indices();
            while let Some((i, c)) = at.next() {
                // `-5` is the short way to write `-n5`, for tools with a count of lines.
                if c.is_ascii_digit() && known.starts_with("n:") && a[1..].bytes().all(|b| b.is_ascii_digit()) {
                    o.given.push(('n', a[1..].to_string()));
                    break;
                }
                let Some(k) = known.find(c).filter(|_| c != ':' && c != '-') else { return misuse(format!("unknown option {a}")) };
                if !known[k + c.len_utf8()..].starts_with(':') {
                    o.given.push((c, String::new()));
                    continue;
                }
                let inside = &letters[i + c.len_utf8()..];
                let value = if inside.is_empty() { args.next() } else { Some(inside.to_owned()) };
                let Some(value) = value else { return misuse(format!("option -{c} needs a value")) };
                o.given.push((c, value));
                break;
            }
        }
        Ok(o)
    }

    pub fn has(&self, c: char) -> bool {
        self.given.iter().any(|g| g.0 == c)
    }

    /// The value that was given last.
    pub fn value(&self, c: char) -> Option<&str> {
        self.all(c).last()
    }

    pub fn all(&self, c: char) -> impl Iterator<Item = &str> {
        self.given.iter().filter(move |g| g.0 == c).map(|g| g.1.as_str())
    }

    pub fn number<T: std::str::FromStr>(&self, c: char, usual: T) -> Result<T, Stop> {
        match self.value(c) {
            None => Ok(usual),
            Some(v) => v.parse().or_else(|_| misuse(format!("-{c}: '{v}' is no number that works here"))),
        }
    }
}

/// The whole life of a tool. `help` begins with how it is called.
pub fn run(name: &str, help: &str, known: &str, work: impl FnOnce(Options, Out) -> Ended) {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `test` and `printf` take what looks like an option as it is.
    if args.first().is_some_and(|a| a == "--help") {
        let _ = writeln!(io::stdout(), "usage: {help}");
        std::process::exit(0);
    }
    let read = if known == "*" { Ok(Options { rest: args, ..Options::default() }) } else { Options::read(args, known) };
    let mut out = Output(BufWriter::with_capacity(32 * 1024, io::stdout()), rt::pty::is_terminal(1));
    let ended = read.and_then(|o| work(o, &mut out)).and_then(|code| Ok(out.0.flush().map(|()| code)?));
    let code = match ended {
        Ok(code) => code,
        // Whoever read it had enough.
        Err(Stop::Io(e)) if e.kind() == io::ErrorKind::BrokenPipe => 141,
        Err(Stop::Io(e)) => tell(name, &e.to_string(), 1),
        Err(Stop::Say(text, code)) => {
            let _ = out.0.flush();
            tell(name, &text, code)
        }
    };
    // Nothing is left to write, and a broken pipe must not be written to again.
    std::process::exit(code);
}

pub fn tell(name: &str, text: &str, code: i32) -> i32 {
    let _ = writeln!(io::stderr(), "{name}: {text}");
    code
}

/// Output that people see at once, and that others get in large pieces.
struct Output(BufWriter<io::Stdout>, bool);

impl Write for Output {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let n = self.0.write(b)?;
        if self.1 && b.contains(&b'\n') {
            self.flush()?;
        }
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()?;
        self.0.get_mut().flush()
    }
}

pub fn open(name: &str) -> Result<Box<dyn BufRead>, Stop> {
    if name == "-" {
        return Ok(Box::new(BufReader::new(io::stdin())));
    }
    match std::fs::metadata(name).and_then(|m| if m.is_dir() { Err(io::Error::other("is a directory")) } else { File::open(name) }) {
        Ok(f) => Ok(Box::new(BufReader::with_capacity(32 * 1024, f))),
        Err(e) => say(format!("{name}: {e}")),
    }
}

/// Goes through the files, or standard input if there are none. One that cannot be read is told, and
/// the result is then 1.
pub fn each(tool: &str, names: &[String], mut work: impl FnMut(&str, &mut dyn BufRead) -> Result<(), Stop>) -> Ended {
    let stdin = ["-".to_owned()];
    let mut code = 0;
    for name in if names.is_empty() { &stdin[..] } else { names } {
        match open(name) {
            Ok(mut f) => work(name, &mut f)?,
            Err(Stop::Say(text, _)) => code = tell(tool, &text, 1),
            Err(e) => return Err(e),
        }
    }
    Ok(code)
}

/// The next line without its end, or `None` after the last one.
pub fn line<'a>(from: &mut dyn BufRead, buf: &'a mut Vec<u8>) -> io::Result<Option<&'a mut Vec<u8>>> {
    buf.clear();
    if from.read_until(b'\n', buf)? == 0 {
        return Ok(None);
    }
    if buf.last() == Some(&b'\n') {
        buf.pop();
    }
    Ok(Some(buf))
}

/// Everything there is, for the few tools that need it at once.
pub fn all_lines(tool: &str, names: &[String]) -> Result<(Vec<Vec<u8>>, i32), Stop> {
    let mut all = Vec::new();
    let mut buf = Vec::new();
    let code = each(tool, names, |_, f| {
        while let Some(l) = line(f, &mut buf)? {
            all.push(l.clone());
        }
        Ok(())
    })?;
    Ok((all, code))
}

/// How many columns a character takes in the terminal. Marks above and below take none.
pub fn width_of(c: char) -> usize {
    match c {
        '\u{300}'..='\u{36f}' | '\u{e31}' | '\u{e34}'..='\u{e3a}' | '\u{e47}'..='\u{e4e}' | '\u{200b}'..='\u{200d}' | '\u{fe0f}' => 0,
        '\u{1100}'..='\u{115f}' | '\u{2e80}'..='\u{d7a3}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ff60}' | '\u{1f300}'..='\u{1faff}' => 2,
        _ => 1,
    }
}

#[cfg(test)]
pub mod test {
    use super::*;

    /// What a tool writes, and its result.
    pub fn tried(args: &[&str], known: &str, work: impl FnOnce(Options, Out) -> Ended) -> (String, i32) {
        let mut out = Vec::new();
        let args = args.iter().map(|s| (*s).to_owned());
        let r = if known == "*" { Ok(Options { rest: args.collect(), ..Options::default() }) } else { Options::read(args, known) };
        let code = match r.and_then(|o| work(o, &mut out)) {
            Ok(c) | Err(Stop::Say(_, c)) => c,
            Err(Stop::Io(e)) => panic!("{e}"),
        };
        (String::from_utf8_lossy(&out).into_owned(), code)
    }

    /// A file for a test.
    pub fn file(name: &str, text: &str) -> String {
        let p = std::env::temp_dir().join(format!("tools-{}-{name}", std::process::id()));
        std::fs::write(&p, text).unwrap();
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn options_are_read() {
        let read = |s: &str, known: &str| Options::read(s.split(' ').map(str::to_owned), known);
        let o = read("-an5 x -e a -eb - -- -z", "ae:n:").unwrap();
        assert!(o.has('a') && !o.has('z'));
        assert_eq!(o.rest, ["x", "-", "-z"]);
        assert_eq!(o.all('e').collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(read("-n5", "n:").unwrap().number('n', 1).unwrap(), 5);
        assert!(read("-nx", "n:").unwrap().number('n', 1).is_err());
        assert!(read("-q", "a").is_err() && read("-n", "n:").is_err() && read("--long", "a").is_err());
        assert_eq!(read("-a x -b", "+a").unwrap().rest, ["x", "-b"]);
        let long = |s: &str| read(s, "aE: cert=E: key=1: check=2");
        let o = long("--cert c x --key=k=y --check -E d -- --cert").unwrap();
        assert_eq!((o.all('E').collect::<Vec<_>>(), o.value('1'), o.has('2')), (vec!["c", "d"], Some("k=y"), true));
        assert_eq!(o.rest, ["x", "--cert"]);
        for bad in ["--cert", "--check=1", "--other", "-1 k", "-2", "---"] {
            assert!(long(bad).is_err(), "{bad}");
        }
    }
}
