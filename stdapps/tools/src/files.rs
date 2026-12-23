//! Tools about files and folders.

use crate::tool::{Ended, Options, Out, Stop, misuse, run, say, tell};
use std::fs::Metadata;
use std::path::Path;

/// Goes through a folder and all in it, by name, without following links. `work` says whether to go
/// into a folder. What cannot be read is told and left out.
pub fn walk(from: &Path, work: &mut dyn FnMut(&Path, &Metadata) -> Result<bool, Stop>) -> Result<(), Stop> {
    // Not one call in the other: folders can be very deep.
    let mut open = vec![from.to_owned()];
    while let Some(p) = open.pop() {
        let read = std::fs::symlink_metadata(&p).map_err(Stop::Io).and_then(|m| {
            if !work(&p, &m)? || !m.is_dir() {
                return Ok(Vec::new());
            }
            let mut inside = std::fs::read_dir(&p)?.map(|e| e.map(|e| e.path())).collect::<Result<Vec<_>, _>>()?;
            inside.sort_by(|a, b| b.cmp(a));
            Ok(inside)
        });
        match read {
            Ok(inside) => open.extend(inside),
            Err(Stop::Io(e)) if e.kind() != std::io::ErrorKind::BrokenPipe => {
                tell("error", &format!("{}: {e}", p.display()), 1);
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Whether a name fits `*`, `?` and `[a-z]`.
fn fits(pattern: &str, name: &str) -> Result<bool, Stop> {
    let mut re = String::from("^");
    let mut signs = pattern.chars().peekable();
    while let Some(c) = signs.next() {
        match c {
            '*' => re.push_str(".*"),
            '?' => re.push('.'),
            '[' => {
                re.push('[');
                if signs.next_if(|c| matches!(c, '!' | '^')).is_some() {
                    re.push('^');
                }
            }
            ']' => re.push(']'),
            '\\' => re.extend(['\\', signs.next().unwrap_or('\\')]),
            '.' | '+' | '(' | ')' | '{' | '}' | '|' | '^' | '$' => re.extend(['\\', c]),
            c => re.push(c),
        }
    }
    re.push('$');
    Ok(crate::regex::Regex::new(&re, true, true).or_else(misuse)?.find(name, 0).is_some())
}

const FIND: &str = "find [folder…] [-name pattern] [-iname pattern] [-type f|d|l] [-size +n|-n[k|M]] [-mtime +n|-n] [-maxdepth n] [-empty]
Lists files and folders for which all of this is true.
  -name '*.txt'   -size +10k larger than 10 KB   -mtime -7 changed in the last 7 days";

pub fn find() {
    run("find", FIND, "*", find_with);
}

/// `+5` is more, `-5` is less, `5` is just that.
fn compares(rule: &str, n: u64) -> Option<bool> {
    Some(match rule.as_bytes().first()? {
        b'+' => n > rule[1..].parse().ok()?,
        b'-' => n < rule[1..].parse().ok()?,
        _ => n == rule.parse().ok()?,
    })
}

fn find_with(o: Options, out: Out) -> Ended {
    let split = o.rest.iter().position(|a| a.starts_with('-')).unwrap_or(o.rest.len());
    let (from, rules) = o.rest.split_at(split);
    let here = [".".to_owned()];
    let mut most = usize::MAX;
    let mut tests: Vec<(&str, &str)> = Vec::new();
    let mut words = rules.iter();
    while let Some(w) = words.next() {
        match w.as_str() {
            "-empty" => tests.push(("-empty", "")),
            "-print" => {}
            "-name" | "-iname" | "-type" | "-size" | "-mtime" | "-maxdepth" => {
                let Some(v) = words.next() else { return misuse(format!("{w} needs a value")) };
                let good = match w.as_str() {
                    "-type" => matches!(v.as_str(), "f" | "d" | "l"),
                    "-size" => compares(v.trim_end_matches(['k', 'M', 'c']), 0).is_some(),
                    "-mtime" => compares(v, 0).is_some(),
                    "-maxdepth" => v.parse().map(|n| most = n).is_ok(),
                    _ => fits(v, "").is_ok(),
                };
                if !good {
                    return misuse(format!("{w}: '{v}' does not work here"));
                }
                tests.push((w, v));
            }
            w => return misuse(format!("{w} is not known. Try find --help")),
        }
    }
    let mut code = 0;
    for f in if from.is_empty() { &here[..] } else { from } {
        let base = Path::new(f);
        if let Err(e) = std::fs::symlink_metadata(base) {
            code = tell("find", &format!("{f}: {e}"), 1);
            continue;
        }
        walk(base, &mut |p, m| {
            let depth = p.strip_prefix(base).map_or(0, |r| r.components().count());
            let name = p.file_name().map_or_else(|| p.to_string_lossy(), |n| n.to_string_lossy());
            for (test, v) in &tests {
                let ok = match *test {
                    "-name" => fits(v, &name)?,
                    "-iname" => fits(&v.to_lowercase(), &name.to_lowercase())?,
                    "-type" => match *v {
                        "f" => m.is_file(),
                        "d" => m.is_dir(),
                        _ => m.is_symlink(),
                    },
                    "-size" => {
                        let unit = if v.ends_with('k') {
                            1 << 10
                        } else if v.ends_with('M') {
                            1 << 20
                        } else {
                            1
                        };
                        m.is_file() && compares(v.trim_end_matches(['k', 'M', 'c']), m.len().div_ceil(unit)).unwrap_or(false)
                    }
                    "-mtime" => m.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|t| compares(v, t.as_secs() / 86400).unwrap_or(false)),
                    "-empty" => {
                        if m.is_dir() {
                            std::fs::read_dir(p)?.next().is_none()
                        } else {
                            m.is_file() && m.len() == 0
                        }
                    }
                    _ => true,
                };
                if !ok {
                    return Ok(depth < most);
                }
            }
            writeln!(out, "{}", p.display())?;
            Ok(depth < most)
        })?;
    }
    Ok(code)
}

pub fn human(n: u64) -> String {
    let (mut v, mut unit) = (n as f64, "B");
    for u in ["K", "M", "G", "T"] {
        if v < 1024.0 {
            break;
        }
        (v, unit) = (v / 1024.0, u);
    }
    if unit == "B" { format!("{n}B") } else { format!("{v:.1}{unit}") }
}

pub fn du() {
    run(
        "du",
        "du [-shab] [file or folder…]\nTells how much is in folders, in KB.\n  -s only the sum   -h with units   -a files as well   -b in bytes",
        "shab",
        du_with,
    );
}

fn du_with(o: Options, out: Out) -> Ended {
    let here = [".".to_owned()];
    let mut code = 0;
    let show = |n: u64| if o.has('h') { human(n) } else { (if o.has('b') { n } else { n.div_ceil(1024) }).to_string() };
    for f in if o.rest.is_empty() { &here[..] } else { &o.rest } {
        let base = Path::new(f);
        if let Err(e) = std::fs::symlink_metadata(base) {
            code = tell("du", &format!("{f}: {e}"), 1);
            continue;
        }
        let mut sizes: std::collections::BTreeMap<std::path::PathBuf, (u64, bool)> = std::collections::BTreeMap::new();
        walk(base, &mut |p, m| {
            let own = if m.is_file() { m.len() } else { 0 };
            sizes.insert(p.to_owned(), (own, m.is_dir()));
            let mut up = p;
            while up != base
                && let Some(parent) = up.parent()
            {
                if let Some(s) = sizes.get_mut(parent) {
                    s.0 += own;
                }
                up = parent;
            }
            Ok(true)
        })?;
        // What is inside comes before its folder.
        for (p, (n, dir)) in sizes.iter().rev() {
            if p == base || !o.has('s') && (*dir || o.has('a')) {
                writeln!(out, "{}\t{}", show(*n), p.display())?;
            }
        }
    }
    Ok(code)
}

pub fn tree() {
    run("tree", "tree [-ad] [-L depth] [folder]\nDraws a folder and all in it.\n  -a hidden files as well   -d only folders   -L how deep", "adL:", tree_with);
}

fn tree_with(o: Options, out: Out) -> Ended {
    let most = o.number('L', 64usize)?;
    let from = match &o.rest[..] {
        [] => ".",
        [f] => f,
        _ => return misuse("only one folder, please"),
    };
    if let Err(e) = std::fs::read_dir(from) {
        return say(format!("{from}: {e}"));
    }
    writeln!(out, "{from}")?;
    let mut count = (0, 0);
    branch(Path::new(from), "", 1, most, &o, &mut count, out)?;
    writeln!(out, "\nfolders: {}, files: {}", count.0, count.1)?;
    Ok(0)
}

fn branch(p: &Path, before: &str, depth: usize, most: usize, o: &Options, count: &mut (usize, usize), out: Out) -> Result<(), Stop> {
    let Ok(read) = std::fs::read_dir(p) else {
        writeln!(out, "{before}└── (cannot be read)")?;
        return Ok(());
    };
    let mut all: Vec<_> = read.flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().is_ok_and(|t| t.is_dir()))).collect();
    all.retain(|(n, dir)| (o.has('a') || !n.starts_with('.')) && (*dir || !o.has('d')));
    all.sort();
    let last = all.len().saturating_sub(1);
    for (i, (name, dir)) in all.into_iter().enumerate() {
        let (mark, room) = if i == last { ("└── ", "    ") } else { ("├── ", "│   ") };
        writeln!(out, "{before}{mark}{name}{}", if dir { "/" } else { "" })?;
        if dir {
            count.0 += 1;
            if depth < most.min(64) {
                branch(&p.join(name), &format!("{before}{room}"), depth + 1, most, o, count, out)?;
            }
        } else {
            count.1 += 1;
        }
    }
    Ok(())
}

pub fn basename() {
    run("basename", "basename path [ending]\nWrites the last part of a path, without the ending.", "", |o, out| {
        let (p, end) = match &o.rest[..] {
            [p] => (p, ""),
            [p, end] => (p, end.as_str()),
            _ => return misuse("which path? Try basename --help"),
        };
        let name = last(p);
        writeln!(out, "{}", name.strip_suffix(end).filter(|n| !n.is_empty()).unwrap_or(name))?;
        Ok(0)
    });
}

fn last(p: &str) -> &str {
    let t = p.trim_end_matches('/');
    if t.is_empty() && !p.is_empty() { "/" } else { t.rsplit('/').next().unwrap_or(t) }
}

pub fn dirname() {
    run("dirname", "dirname path…\nWrites paths without their last part.", "", |o, out| {
        if o.rest.is_empty() {
            return misuse("which path? Try dirname --help");
        }
        for p in &o.rest {
            writeln!(out, "{}", folder(p))?;
        }
        Ok(0)
    });
}

fn folder(p: &str) -> &str {
    match p.trim_end_matches('/').rsplit_once('/') {
        Some((d, _)) if d.trim_end_matches('/').is_empty() => "/",
        Some((d, _)) => d.trim_end_matches('/'),
        None if p.starts_with('/') => "/",
        None => ".",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::test::tried;

    #[test]
    fn names_fit_patterns() {
        for (p, n, want) in
            [("*.txt", "a.txt", true), ("*.txt", "a.txtx", false), ("a?c", "abc", true), ("[!a]*", "bc", true), ("a+b", "a+b", true), ("*", "", true)]
        {
            assert_eq!(fits(p, n).unwrap(), want, "{p}");
        }
        assert!(fits("[a", "a").is_err());
    }

    #[test]
    fn folders_are_gone_through() {
        let base = std::env::temp_dir().join(format!("tools-walk-{}", std::process::id()));
        std::fs::create_dir_all(base.join("a/b")).unwrap();
        std::fs::write(base.join("a/b/x.txt"), vec![0; 3000]).unwrap();
        std::fs::write(base.join("a/.y"), "").unwrap();
        std::fs::write(base.join("z.txt"), "12").unwrap();
        let root = base.to_string_lossy().into_owned();
        let find = |a: &[&str]| {
            let (t, code) = tried(&[&[root.as_str()], a].concat(), "*", find_with);
            (t.lines().map(|l| l[root.len()..].trim_start_matches(['/', '\\']).replace('\\', "/")).collect::<Vec<_>>().join(" "), code)
        };
        assert_eq!(find(&["-name", "*.txt"]).0, "a/b/x.txt z.txt");
        assert_eq!(find(&["-type", "d"]).0, " a a/b");
        assert_eq!(find(&["-type", "f", "-empty"]).0, "a/.y");
        assert_eq!(find(&["-size", "+2k"]).0, "a/b/x.txt");
        assert_eq!(find(&["-maxdepth", "1", "-iname", "Z*"]).0, "z.txt");
        assert_eq!((find(&["-type", "x"]).1, find(&["-name"]).1, find(&["-delete"]).1), (2, 2, 2));
        let first = |s: String| s.split('\t').next().unwrap().to_owned();
        assert_eq!(first(tried(&["-sb", &root], "shab", du_with).0), "3002");
        assert_eq!(first(tried(&["-sh", &root], "shab", du_with).0), "2.9K");
        let t = tried(&[&root], "adL:", tree_with).0;
        assert!(t.ends_with("├── a/\n│   └── b/\n│       └── x.txt\n└── z.txt\n\nfolders: 2, files: 2\n"), "{t}");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn paths_are_taken_apart() {
        for (p, name, dir) in [("/a/b.c", "b.c", "/a"), ("a", "a", "."), ("/a", "a", "/"), ("/", "/", "/"), ("a//b//", "b", "a"), ("", "", ".")] {
            assert_eq!((last(p), folder(p)), (name, dir), "{p}");
        }
    }
}
