//! `grep` and `sed`.

use crate::regex::{Places, Regex};
use crate::tool::{Ended, Options, Out, Stop, each, line, misuse, run, tell};

const GREP: &str = "grep [-EFivnclqorwhHsx] [-e pattern] [-m count] [-A n] [-B n] [-C n] pattern [file…]
Prints the lines in which a pattern is found.
  -E extended pattern   -F plain text       -i capital letters do not matter
  -v lines without it   -n line numbers     -c only count        -o only what was found
  -l names of files     -q only the result  -w whole words       -x whole lines
  -r folders as well    -h, -H without, with names of files       -A, -B, -C lines around";

pub fn grep() {
    run("grep", GREP, "EFGivnclqorRwhHsxe:m:A:B:C:", grep_with);
}

fn grep_with(o: Options, out: Out) -> Ended {
    let mut rest = o.rest.clone();
    let mut texts: Vec<String> = o.all('e').map(str::to_owned).collect();
    if texts.is_empty() {
        if rest.is_empty() {
            return misuse("which pattern? Try grep --help");
        }
        texts.push(rest.remove(0));
    }
    let mut patterns = Vec::new();
    for t in texts.iter().flat_map(|t| t.split('\n')) {
        patterns.push(if o.has('F') { Regex::exactly(t, !o.has('i')) } else { Regex::new(t, o.has('E'), !o.has('i')).or_else(misuse)? });
    }
    let recursive = o.has('r') || o.has('R');
    let mut code = 0;
    let names = if recursive {
        let from = if rest.is_empty() { vec![".".to_owned()] } else { rest };
        let mut all = Vec::new();
        for f in from {
            crate::files::walk(std::path::Path::new(&f), &mut |p, m| {
                if m.is_file() {
                    all.push(p.to_string_lossy().strip_prefix("./").map_or_else(|| p.to_string_lossy().into_owned(), str::to_owned));
                }
                Ok(true)
            })?;
        }
        if all.is_empty() {
            return Ok(1);
        }
        all
    } else {
        rest
    };
    let with_name = !o.has('h') && (o.has('H') || names.len() > 1 || recursive);
    let around = o.number('C', 0usize)?;
    let (before, after) = (o.number('B', around)?, o.number('A', around)?);
    let most = o.number('m', usize::MAX)?;
    let color = !o.has('v') && rt::pty::is_terminal(1);
    let is_word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let fits = |t: &str, m: &Places| {
        let (a, b) = (m[0].unwrap_or(0), m[1].unwrap_or(0));
        (!o.has('x') || a == 0 && b == t.len()) && (!o.has('w') || b > a && !is_word(t[..a].chars().next_back()) && !is_word(t[b..].chars().next()))
    };
    let mut any = false;
    let mut buf = Vec::new();
    let read = each("grep", &names, |name, f| {
        let label = if with_name { format!("{}:", if name == "-" { "(input)" } else { name }) } else { String::new() };
        let (mut count, mut n, mut left) = (0usize, 0usize, 0usize);
        let mut kept: std::collections::VecDeque<(usize, Vec<u8>)> = std::collections::VecDeque::new();
        while let Some(l) = line(f, &mut buf)? {
            n += 1;
            let text = String::from_utf8_lossy(l);
            let mut places: Vec<Places> =
                patterns.iter().flat_map(|p| p.all(&text)).filter(|m| fits(&text, m)).take(if color || o.has('o') { 1000 } else { 1 }).collect();
            let number = |mark: &str| if o.has('n') { format!("{n}{mark}") } else { String::new() };
            if places.is_empty() != o.has('v') {
                if left > 0 {
                    left -= 1;
                    writeln!(out, "{}{}{text}", label.replace(':', "-"), number("-"))?;
                } else if before > 0 {
                    kept.push_back((n, l.clone()));
                    if kept.len() > before {
                        kept.pop_front();
                    }
                }
                continue;
            }
            count += 1;
            any = true;
            if o.has('q') || o.has('l') {
                break;
            }
            if !o.has('c') {
                if text.contains('\0') {
                    writeln!(out, "{label} this is no text, but the pattern is in it")?;
                    break;
                }
                for (k, l) in kept.drain(..) {
                    let k = if o.has('n') { format!("{k}-") } else { String::new() };
                    writeln!(out, "{}{k}{}", label.replace(':', "-"), String::from_utf8_lossy(&l))?;
                }
                places.sort();
                if o.has('o') {
                    for m in places.iter().filter(|m| m[1] > m[0]) {
                        writeln!(out, "{label}{}{}", number(":"), &text[m[0].unwrap_or(0)..m[1].unwrap_or(0)])?;
                    }
                } else if color {
                    write!(out, "{label}{}", number(":"))?;
                    let mut at = 0;
                    for (a, b) in places.iter().filter_map(|m| Some((m[0]?, m[1]?))) {
                        if a >= at && b > a {
                            write!(out, "{}\x1b[1;31m{}\x1b[0m", &text[at..a], &text[a..b])?;
                            at = b;
                        }
                    }
                    writeln!(out, "{}", &text[at..])?;
                } else {
                    writeln!(out, "{label}{}{text}", number(":"))?;
                }
            }
            left = after;
            if count >= most {
                break;
            }
        }
        if o.has('c') {
            writeln!(out, "{label}{count}")?;
        }
        if o.has('l') && count > 0 {
            writeln!(out, "{name}")?;
        }
        Ok(())
    })?;
    if read != 0 {
        code = 2;
    }
    Ok(if any && (code == 0 || o.has('q')) { 0 } else { code.max(i32::from(!any)) })
}

const SED: &str = "sed [-nEi] [-e script] script [file…]
Changes lines. A script has commands, with a `;` or a new line between them:
  s/pattern/new/flags   replaces; & is what was found, \\1 a group; flags: g all, i, p, a number
  p prints   d leaves out   q stops   = prints the number of the line   y/abc/xyz/ changes signs
  In front of a command: 3   $   2,5   /pattern/   /from/,/to/   and ! for all others
  -n prints only what p prints   -E extended patterns   -i changes the files themselves";

enum At {
    Line(usize),
    Last,
    Pattern(Regex),
}

enum Do {
    Replace { find: Regex, with: Vec<Part>, nth: usize, all: bool, print: bool },
    Signs(Vec<(char, char)>),
    Print,
    Delete,
    Quit,
    Number,
}

enum Part {
    Text(String),
    Group(usize),
}

struct Edit {
    from: Option<At>,
    to: Option<At>,
    not: bool,
    inside: bool,
    what: Do,
}

pub fn sed() {
    run("sed", SED, "nErie:", sed_with);
}

fn sed_with(o: Options, out: Out) -> Ended {
    let mut rest = o.rest.clone();
    let mut script = o.all('e').collect::<Vec<_>>().join("\n");
    if !o.has('e') {
        if rest.is_empty() {
            return misuse("which script? Try sed --help");
        }
        script = rest.remove(0);
    }
    let extended = o.has('E') || o.has('r');
    if !o.has('i') {
        let mut edits = read_script(&script, extended).or_else(misuse)?;
        // The files count as one, and the last line is known only with the one after it.
        let mut state = Lines { n: 0, held: None, quit: false };
        let code = each("sed", &rest, |_, f| {
            let mut buf = Vec::new();
            while !state.quit
                && let Some(l) = line(f, &mut buf)?
            {
                let l = String::from_utf8_lossy(l).into_owned();
                if let Some(h) = state.held.replace(l) {
                    state.edit(&mut edits, h, false, o.has('n'), out)?;
                }
            }
            Ok(())
        })?;
        if let Some(h) = state.held.take().filter(|_| !state.quit) {
            state.edit(&mut edits, h, true, o.has('n'), out)?;
        }
        return Ok(code);
    }
    let mut code = 0;
    for name in &rest {
        let mut edits = read_script(&script, extended).or_else(misuse)?;
        let old = match std::fs::read(name) {
            Ok(d) => String::from_utf8(d).or_else(|_| misuse(format!("{name}: this is no text")))?,
            Err(e) => {
                code = tell("sed", &format!("{name}: {e}"), 1);
                continue;
            }
        };
        let mut new = Vec::new();
        let mut state = Lines { n: 0, held: None, quit: false };
        let mut all = old.lines().peekable();
        while let Some(l) = all.next().filter(|_| !state.quit) {
            state.edit(&mut edits, l.into(), all.peek().is_none(), o.has('n'), &mut new)?;
        }
        // The file is whole at any time: the new one takes its place when it is complete.
        let part = format!("{name}.new");
        std::fs::write(&part, new)?;
        std::fs::rename(&part, name)?;
    }
    Ok(code)
}

struct Lines {
    n: usize,
    held: Option<String>,
    quit: bool,
}

impl Lines {
    fn edit(&mut self, edits: &mut [Edit], mut l: String, last: bool, quiet: bool, out: Out) -> Result<(), Stop> {
        self.n += 1;
        let n = self.n;
        for e in edits {
            let is = |a: &At| match a {
                At::Line(k) => *k == n,
                At::Last => last,
                At::Pattern(p) => p.find(&l, 0).is_some(),
            };
            let here = match (&e.from, &e.to) {
                (None, _) => true,
                (Some(a), None) => is(a),
                (Some(_), Some(b)) if e.inside => {
                    let past = matches!(b, At::Line(k) if *k < n);
                    e.inside = !past && !is(b);
                    !past
                }
                (Some(a), Some(b)) => {
                    let begins = is(a);
                    e.inside = begins && !matches!(b, At::Line(k) if *k <= n);
                    begins
                }
            };
            if here == e.not {
                continue;
            }
            match &e.what {
                Do::Replace { find, with, nth, all, print } => {
                    if let Some(new) = replace(&l, find, with, *nth, *all) {
                        l = new;
                        if *print {
                            writeln!(out, "{l}")?;
                        }
                    }
                }
                Do::Signs(map) => l = l.chars().map(|c| map.iter().find(|m| m.0 == c).map_or(c, |m| m.1)).collect(),
                Do::Print => writeln!(out, "{l}")?,
                Do::Number => writeln!(out, "{n}")?,
                Do::Delete => return Ok(()),
                Do::Quit => {
                    self.quit = true;
                    break;
                }
            }
        }
        if !quiet {
            writeln!(out, "{l}")?;
        }
        Ok(())
    }
}

fn replace(l: &str, find: &Regex, with: &[Part], nth: usize, all: bool) -> Option<String> {
    let mut out = String::new();
    let mut at = 0;
    let mut some = false;
    for (i, m) in find.all(l).enumerate() {
        let (Some(a), Some(b)) = (m[0], m[1]) else { continue };
        // An empty match right after another one is none.
        if i + 1 < nth || a == b && a == at && i > 0 && some {
            continue;
        }
        out.push_str(&l[at..a]);
        for p in with {
            match p {
                Part::Text(t) => out.push_str(t),
                Part::Group(g) => out.push_str(m.get(2 * g).copied().flatten().zip(m.get(2 * g + 1).copied().flatten()).map_or("", |(a, b)| &l[a..b])),
            }
        }
        (at, some) = (b, true);
        if !all {
            break;
        }
    }
    some.then(|| out + &l[at..])
}

type Script<'a> = std::iter::Peekable<std::str::Chars<'a>>;

fn read_script(s: &str, extended: bool) -> Result<Vec<Edit>, String> {
    let mut s = s.chars().peekable();
    let mut all = Vec::new();
    loop {
        while s.next_if(|c| c.is_whitespace() || *c == ';').is_some() {}
        if s.peek().is_none() {
            return Ok(all);
        }
        let from = read_place(&mut s, extended)?;
        let to = if from.is_some() && s.next_if_eq(&',').is_some() { Some(read_place(&mut s, extended)?.ok_or("a place has to follow the ,")?) } else { None };
        while s.next_if_eq(&' ').is_some() {}
        let not = s.next_if_eq(&'!').is_some();
        let what = match s.next() {
            Some('p') => Do::Print,
            Some('d') => Do::Delete,
            Some('q') => Do::Quit,
            Some('=') => Do::Number,
            Some('s') => read_replace(&mut s, extended)?,
            Some('y') => {
                let mark = s.next().ok_or("y needs its signs")?;
                let (a, b) = (until(&mut s, mark)?, until(&mut s, mark)?);
                if a.chars().count() != b.chars().count() {
                    return Err("y needs as many signs on both sides".into());
                }
                Do::Signs(a.chars().zip(b.chars()).collect())
            }
            Some(c) => return Err(format!("the command {c} is not known")),
            None => return Err("a command is missing".into()),
        };
        while s.next_if_eq(&' ').is_some() {}
        if let Some(c) = s.peek().filter(|c| !matches!(c, ';' | '\n')) {
            return Err(format!("{c} is too much after the command"));
        }
        all.push(Edit { from, to, not, inside: false, what });
    }
}

fn read_place(s: &mut Script, extended: bool) -> Result<Option<At>, String> {
    Ok(match s.peek() {
        Some('$') => {
            s.next();
            Some(At::Last)
        }
        Some('/') => {
            s.next();
            Some(At::Pattern(Regex::new(&until(s, '/')?, extended, true)?))
        }
        Some(c) if c.is_ascii_digit() => {
            let mut n = String::new();
            while let Some(d) = s.next_if(char::is_ascii_digit) {
                n.push(d);
            }
            Some(At::Line(n.parse().map_err(|_| "this number is too large")?))
        }
        _ => None,
    })
}

/// The text up to a mark. A backslash in front of it makes it a part of the text.
fn until(s: &mut Script, mark: char) -> Result<String, String> {
    let mut out = String::new();
    loop {
        match s.next() {
            None => return Err(format!("another {mark} is missing")),
            Some(c) if c == mark => return Ok(out),
            Some('\\') => match s.next() {
                Some(c) if c == mark => out.push(c),
                Some(c) => out.extend(['\\', c]),
                None => return Err(format!("another {mark} is missing")),
            },
            Some(c) => out.push(c),
        }
    }
}

fn read_replace(s: &mut Script, extended: bool) -> Result<Do, String> {
    let mark = s.next().ok_or("s needs a pattern")?;
    let (pattern, new) = (until(s, mark)?, until(s, mark)?);
    let (mut all, mut print, mut plain, mut nth) = (false, false, true, 0);
    while let Some(c) = s.next_if(|c| c.is_ascii_alphanumeric()) {
        match c {
            'g' => all = true,
            'p' => print = true,
            'i' | 'I' => plain = false,
            c => nth = nth * 10 + c.to_digit(10).ok_or_else(|| format!("the flag {c} is not known"))? as usize,
        }
    }
    let find = Regex::new(&pattern, extended, plain)?;
    let mut with = Vec::new();
    let mut text = String::new();
    let mut signs = new.chars();
    while let Some(c) = signs.next() {
        let group = match c {
            '&' => 0,
            '\\' => match signs.next() {
                Some(d @ '0'..='9') => d as usize - '0' as usize,
                Some('n') => {
                    text.push('\n');
                    continue;
                }
                Some('t') => {
                    text.push('\t');
                    continue;
                }
                c => {
                    text.extend(c);
                    continue;
                }
            },
            c => {
                text.push(c);
                continue;
            }
        };
        if group > find.groups {
            return Err(format!("the pattern has no group {group}"));
        }
        with.push(Part::Text(std::mem::take(&mut text)));
        with.push(Part::Group(group));
    }
    with.push(Part::Text(text));
    Ok(Do::Replace { find, with, nth: nth.max(1), all, print })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::test::{file, tried};

    fn grep(args: &[&str]) -> (String, i32) {
        tried(args, "EFGivnclqorRwhHsxe:m:A:B:C:", grep_with)
    }

    fn sed(script: &str, text: &str) -> String {
        let f = file(&format!("sed-{}", script.len()), text);
        let r = tried(&["-n", script.strip_prefix("-n ").unwrap_or(script), &f][usize::from(!script.starts_with("-n "))..], "nErie:", sed_with);
        std::fs::remove_file(f).unwrap();
        r.0
    }

    #[test]
    fn grep_prints_lines() {
        let f = file("grep", "one\nTwo\nthree two\ntwofold\n");
        assert_eq!(grep(&["two", &f]), ("three two\ntwofold\n".into(), 0));
        assert_eq!(grep(&["-inw", "two", &f]), ("2:Two\n3:three two\n".into(), 0));
        assert_eq!(grep(&["-c", "o", &f]), ("4\n".into(), 0));
        assert_eq!(grep(&["-v", "t", &f]), ("one\nTwo\n".into(), 0));
        assert_eq!(grep(&["-oE", "t[a-z]+|O", &f]).0, "three\ntwo\ntwofold\n");
        assert_eq!(grep(&["-A1", "-n", "one", &f]).0, "1:one\n2-Two\n");
        assert_eq!(grep(&["-B1", "fold", &f]).0, "three two\ntwofold\n");
        assert_eq!(grep(&["-H", "-m1", "o", &f]).0, format!("{f}:one\n"));
        assert_eq!(grep(&["zero", &f]).1, 1);
        assert_eq!(grep(&["-E", "(", &f]).1, 2);
        assert_eq!(grep(&["x", "/no/such"]).1, 2);
        assert_eq!(grep(&["-l", "one", &f]).0, format!("{f}\n"));
        std::fs::remove_file(f).unwrap();
    }

    #[test]
    fn sed_changes_lines() {
        let t = "one\ntwo\nthree\nfour\n";
        for (script, want) in [
            ("s/o/0/", "0ne\ntw0\nthree\nf0ur\n"),
            ("s/e/E/2", "one\ntwo\nthreE\nfour\n"),
            ("s/[a-e]/<&>/g", "on<e>\ntwo\nthr<e><e>\nfour\n"),
            (r"s/\(.\)\(.\)/\2\1/", "noe\nwto\nhtree\nofur\n"),
            ("2d", "one\nthree\nfour\n"),
            ("2,3d", "one\nfour\n"),
            ("/two/,$d", "one\n"),
            ("-n 2,3p", "two\nthree\n"),
            ("-n $p", "four\n"),
            ("2q", "one\ntwo\n"),
            ("-n $=", "4\n"),
            ("1!d; s|o|/|", "/ne\n"),
            ("y/ot/01/", "0ne\n1w0\n1hree\nf0ur\n"),
            ("s/x*/-/g; 2,$d", "-o-n-e-\n"),
        ] {
            assert_eq!(sed(script, t), want, "{script}");
        }
        assert_eq!(sed("s/a/b", t), "", "a mistake writes nothing");
    }
}
