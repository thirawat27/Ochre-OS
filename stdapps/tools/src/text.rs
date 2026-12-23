//! Tools that go through text line by line.

use crate::regex::class;
use crate::tool::{Ended, Options, Out, all_lines, each, line, misuse, run, say};
use std::collections::VecDeque;
use std::io::{BufRead, Read, Write};

pub fn cat() {
    run("cat", "cat [-n] [file…]\nWrites files one after the other. - is standard input.\n  -n numbers the lines", "n", |o, out| {
        let mut n = 0;
        each("cat", &o.rest, |_, f| {
            if !o.has('n') {
                std::io::copy(f, out)?;
                return Ok(());
            }
            let mut buf = Vec::new();
            while line(f, &mut buf)?.is_some() {
                n += 1;
                write!(out, "{n:>6}  ")?;
                out.write_all(&buf)?;
                out.write_all(b"\n")?;
            }
            Ok(())
        })
    });
}

const HEAD: &str = "head [-n count] [-c bytes] [file…]\nWrites the beginning of files: 10 lines, if nothing else is said.";
const TAIL: &str = "tail [-n count] [-c bytes] [file…]\nWrites the end of files: 10 lines, if nothing else is said. -n +5 begins with line 5.";

pub fn head() {
    run("head", HEAD, "n:c:", head_with);
}

fn title(names: &[String], name: &str, out: Out) -> std::io::Result<()> {
    if names.len() > 1 { writeln!(out, "==> {name} <==") } else { Ok(()) }
}

fn head_with(o: Options, out: Out) -> Ended {
    let (lines, bytes) = (o.number('n', 10usize)?, o.number('c', 0u64)?);
    each("head", &o.rest, |name, f| {
        title(&o.rest, name, out)?;
        if o.has('c') {
            std::io::copy(&mut f.take(bytes), out)?;
            return Ok(());
        }
        let mut buf = Vec::new();
        for _ in 0..lines {
            buf.clear();
            if f.read_until(b'\n', &mut buf)? == 0 {
                break;
            }
            out.write_all(&buf)?;
        }
        Ok(())
    })
}

pub fn tail() {
    run("tail", TAIL, "n:c:", tail_with);
}

fn tail_with(o: Options, out: Out) -> Ended {
    let from = o.value('n').and_then(|v| v.strip_prefix('+')).map(str::parse::<usize>);
    let from = match from {
        Some(Err(_)) => return misuse("-n: a number has to follow the +"),
        Some(Ok(n)) => Some(n),
        None => None,
    };
    let lines = if from.is_some() { 0 } else { o.number('n', 10usize)? };
    let bytes = o.number('c', 0usize)?;
    each("tail", &o.rest, |name, f| {
        title(&o.rest, name, out)?;
        let mut buf = Vec::new();
        if o.has('c') {
            let mut kept = VecDeque::new();
            loop {
                let piece = f.fill_buf()?;
                let n = piece.len();
                if n == 0 {
                    break;
                }
                kept.extend(piece);
                f.consume(n);
                kept.drain(..kept.len().saturating_sub(bytes));
            }
            out.write_all(kept.make_contiguous())?;
            return Ok(());
        }
        let mut kept: VecDeque<Vec<u8>> = VecDeque::new();
        let mut n = 0;
        while f.read_until(b'\n', &mut buf)? > 0 {
            n += 1;
            if from.is_some_and(|f| n >= f) {
                out.write_all(&buf)?;
            } else if lines > 0 {
                if kept.len() == lines {
                    kept.pop_front();
                }
                kept.push_back(std::mem::take(&mut buf));
            }
            buf.clear();
        }
        for l in kept {
            out.write_all(&l)?;
        }
        Ok(())
    })
}

pub fn wc() {
    run("wc", "wc [-lwcm] [file…]\nCounts lines (-l), words (-w), bytes (-c) and characters (-m).", "lwcm", wc_with);
}

fn wc_with(o: Options, out: Out) -> Ended {
    let all = !"lwcm".chars().any(|c| o.has(c));
    let mut sum = [0u64; 4];
    let show = |out: Out, n: &[u64; 4], name: &str| {
        let shown = [('l', all), ('w', all), ('m', false), ('c', all)];
        let row: Vec<String> = shown.iter().zip(n).filter(|((c, usual), _)| *usual || o.has(*c)).map(|(_, n)| format!("{n:>7}")).collect();
        writeln!(out, "{}", format!("{} {}", row.join(" "), if name == "-" { "" } else { name }).trim())
    };
    let code = each("wc", &o.rest, |name, f| {
        let mut n = [0u64; 4];
        let mut in_word = false;
        loop {
            let piece = f.fill_buf()?;
            let len = piece.len();
            if len == 0 {
                break;
            }
            for b in piece {
                n[0] += u64::from(*b == b'\n');
                n[1] += u64::from(!in_word && !b.is_ascii_whitespace());
                n[2] += u64::from(b & 0xc0 != 0x80);
                in_word = !b.is_ascii_whitespace();
            }
            n[3] += len as u64;
            f.consume(len);
        }
        sum.iter_mut().zip(n).for_each(|(s, n)| *s += n);
        Ok(show(out, &n, name)?)
    })?;
    if o.rest.len() > 1 {
        show(out, &sum, "total")?;
    }
    Ok(code)
}

const SORT: &str = "sort [-rnuf] [-t mark] [-k column] [-o file] [file…]
Sorts lines.
  -r backwards   -n by numbers   -u every line once   -f capital letters do not matter
  -k 2 sorts by the second column, -t : says what stands between columns";

pub fn sort() {
    run("sort", SORT, "rnuft:k:o:", sort_with);
}

fn sort_with(o: Options, out: Out) -> Ended {
    let column = match o.value('k') {
        None => 0,
        Some(k) => k.split(',').next().and_then(|k| k.parse().ok()).filter(|k| *k > 0).map_or_else(|| misuse(format!("-k: '{k}' is no column")), Ok)?,
    };
    let (mut all, code) = all_lines("sort", &o.rest)?;
    let key = |l: &[u8]| {
        let l = String::from_utf8_lossy(l).into_owned();
        let l = match (column, o.value('t')) {
            (0, _) => l,
            (k, Some(t)) if !t.is_empty() => l.split(t).nth(k - 1).unwrap_or("").to_owned(),
            (k, _) => l.split_whitespace().skip(k - 1).collect::<Vec<_>>().join(" "),
        };
        if o.has('f') { l.to_lowercase() } else { l }
    };
    if o.has('n') {
        let number = |l: &str| {
            let l = l.trim_start();
            let end = l.char_indices().find(|(i, c)| !(c.is_ascii_digit() || *c == '.' || *i == 0 && *c == '-')).map_or(l.len(), |c| c.0);
            l[..end].parse::<f64>().unwrap_or(0.0)
        };
        let mut keyed: Vec<_> = all.into_iter().map(|l| (number(&key(&l)), l)).collect();
        keyed.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        if o.has('u') {
            keyed.dedup_by(|a, b| a.0 == b.0);
        }
        all = keyed.into_iter().map(|k| k.1).collect();
    } else {
        let mut keyed: Vec<_> = all.into_iter().map(|l| (key(&l), l)).collect();
        keyed.sort();
        if o.has('u') {
            keyed.dedup_by(|a, b| a.0 == b.0);
        }
        all = keyed.into_iter().map(|k| k.1).collect();
    }
    if o.has('r') {
        all.reverse();
    }
    let mut text = Vec::new();
    for l in &all {
        let to: Out = if o.has('o') { &mut text } else { &mut *out };
        to.write_all(l)?;
        to.write_all(b"\n")?;
    }
    if let Some(name) = o.value('o') {
        std::fs::write(name, text)?;
    }
    Ok(code)
}

pub fn uniq() {
    run(
        "uniq",
        "uniq [-cdui] [file]\nLeaves out lines that are the same as the one before.\n  -c counts them   -d only repeated ones   -u only single ones   -i capital letters do not matter",
        "cdui",
        uniq_with,
    );
}

fn uniq_with(o: Options, out: Out) -> Ended {
    if o.rest.len() > 1 {
        return misuse("only one file, please");
    }
    let mut held: Option<(Vec<u8>, usize)> = None;
    let mut tell = |h: Option<(Vec<u8>, usize)>| -> std::io::Result<()> {
        let Some((l, n)) = h.filter(|h| !(o.has('d') && h.1 < 2 || o.has('u') && h.1 > 1)) else { return Ok(()) };
        if o.has('c') {
            write!(out, "{n:>7} ")?;
        }
        out.write_all(&l)?;
        out.write_all(b"\n")
    };
    let mut buf = Vec::new();
    let code = each("uniq", &o.rest, |_, f| {
        while let Some(l) = line(f, &mut buf)? {
            match &mut held {
                Some((h, n)) if h == l || o.has('i') && String::from_utf8_lossy(h).to_lowercase() == String::from_utf8_lossy(l).to_lowercase() => *n += 1,
                _ => tell(held.replace((l.clone(), 1)))?,
            }
        }
        Ok(())
    })?;
    tell(held)?;
    Ok(code)
}

const CUT: &str = "cut -f list [-d mark] [-s] [file…]   or   cut -c list [file…]
Writes parts of lines: columns (-f) or characters (-c). A list is like 1,3-5,7-
  -d what stands between columns (a tab, if not said)   -s leaves out lines without it";

pub fn cut() {
    run("cut", CUT, "f:c:d:s", cut_with);
}

fn cut_with(o: Options, out: Out) -> Ended {
    let Some(list) = o.value('f').or(o.value('c')) else { return misuse("which part? Try cut --help") };
    let mut parts = Vec::new();
    for p in list.split(',') {
        let number = |s: &str, usual: usize| if s.is_empty() { Some(usual) } else { s.parse().ok().filter(|n| *n > 0) };
        let range = match p.split_once('-') {
            Some(("", "")) | None if p.is_empty() || p == "-" => None,
            Some((a, b)) => number(a, 1).zip(number(b, usize::MAX)),
            None => number(p, 0).map(|n| (n, n)),
        };
        let Some(range) = range.filter(|(a, b)| a <= b) else { return misuse(format!("'{p}' is no part")) };
        parts.push(range);
    }
    let wanted = |i: usize| parts.iter().any(|(a, b)| (*a..=*b).contains(&(i + 1)));
    let mark = o.value('d').unwrap_or("\t");
    if mark.is_empty() {
        return misuse("-d needs a character");
    }
    let mut buf = Vec::new();
    each("cut", &o.rest, |_, f| {
        while let Some(l) = line(f, &mut buf)? {
            let l = String::from_utf8_lossy(l);
            if o.has('f') {
                if l.contains(mark) {
                    let kept: Vec<&str> = l.split(mark).enumerate().filter(|(i, _)| wanted(*i)).map(|p| p.1).collect();
                    writeln!(out, "{}", kept.join(mark))?;
                } else if !o.has('s') {
                    writeln!(out, "{l}")?;
                }
            } else {
                writeln!(out, "{}", l.chars().enumerate().filter(|(i, _)| wanted(*i)).map(|c| c.1).collect::<String>())?;
            }
        }
        Ok(())
    })
}

const TR: &str = "tr [-cds] from [to]
Changes characters of standard input: a-z  [:upper:]  \\n  \\t
  -d leaves them out   -s writes repeated ones once   -c means all others";

pub fn tr() {
    run("tr", TR, "+cds", |o, out| tr_with(&o, &mut std::io::stdin().lock(), out));
}

/// The characters of `a-z`, `[:upper:]` and so on.
fn signs(s: &str) -> Result<Vec<char>, crate::tool::Stop> {
    let mut all: Vec<char> = Vec::new();
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if let Some((name, after)) = rest.strip_prefix("[:").and_then(|r| r.split_once(":]")) {
            let Some(parts) = class(name).filter(|_| name != "print" && name != "graph") else { return misuse(format!("[:{name}:] does not work here")) };
            all.extend(parts.into_iter().flat_map(|(a, b)| a..=b));
            rest = after;
            continue;
        }
        rest = &rest[c.len_utf8()..];
        let mut one = |c: char| {
            if c != '\\' {
                return c;
            }
            let next = rest.chars().next().unwrap_or('\\');
            rest = &rest[next.len_utf8().min(rest.len())..];
            match next {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                '0' => '\0',
                c => c,
            }
        };
        let from = one(c);
        let to = rest.strip_prefix('-').and_then(|r| r.chars().next());
        if let Some(to) = to {
            if to < from {
                return misuse(format!("{from}-{to} is the wrong way round"));
            }
            rest = &rest[1 + to.len_utf8()..];
            all.extend(from..=to);
        } else {
            all.push(from);
        }
    }
    Ok(all)
}

fn tr_with(o: &Options, from: &mut dyn BufRead, out: Out) -> Ended {
    let (a, b) = match &o.rest[..] {
        [a] if o.has('d') || o.has('s') => (signs(a)?, Vec::new()),
        [a, b] if !o.has('d') || o.has('s') => (signs(a)?, signs(b)?),
        _ => return misuse("this needs what to change and into what. Try tr --help"),
    };
    let change = !o.has('d') && o.rest.len() == 2;
    if change && b.is_empty() {
        return misuse("nothing to change it into");
    }
    let map: std::collections::HashMap<char, usize> = a.iter().enumerate().rev().map(|(i, c)| (*c, i)).collect();
    let squeezed: std::collections::HashSet<char> = if o.rest.len() == 2 { b.iter().copied().collect() } else { a.iter().copied().collect() };
    let mut last = None;
    let mut buf = Vec::new();
    while from.read_until(b'\n', &mut buf)? > 0 {
        let mut new = String::new();
        for c in String::from_utf8_lossy(&buf).chars() {
            let place = if o.has('c') { map.get(&c).map_or(Some(usize::MAX), |_| None) } else { map.get(&c).copied() };
            if place.is_some() && o.has('d') {
                continue;
            }
            let c = place.filter(|_| change).map_or(c, |p| b[p.min(b.len() - 1)]);
            let once = o.has('s') && if o.has('c') && o.rest.len() == 1 { !squeezed.contains(&c) } else { squeezed.contains(&c) };
            if once && last == Some(c) {
                continue;
            }
            last = Some(c);
            new.push(c);
        }
        out.write_all(new.as_bytes())?;
        buf.clear();
    }
    Ok(0)
}

pub fn tee() {
    run("tee", "tee [-a] [file…]\nWrites standard input to the files and to standard output.\n  -a adds to the end of the files", "a", |o, out| {
        let mut files = Vec::new();
        for name in &o.rest {
            match std::fs::OpenOptions::new().create(true).write(true).append(o.has('a')).truncate(!o.has('a')).open(name) {
                Ok(f) => files.push(f),
                Err(e) => return say(format!("{name}: {e}")),
            }
        }
        let mut from = std::io::stdin().lock();
        loop {
            let piece = from.fill_buf()?;
            let n = piece.len();
            if n == 0 {
                return Ok(0);
            }
            for f in &mut files {
                f.write_all(piece)?;
            }
            out.write_all(piece)?;
            out.flush()?;
            from.consume(n);
        }
    });
}

pub fn seq() {
    run("seq", "seq [-s mark] [from [step]] to\nWrites numbers, one in a line.\n  -s what stands between them", "*", seq_with);
}

/// It reads its options itself, because of numbers like -5.
fn seq_with(o: Options, out: Out) -> Ended {
    let (mark, rest) = match &o.rest[..] {
        [s, mark, rest @ ..] if s == "-s" => (mark.as_str(), rest),
        rest => ("\n", rest),
    };
    let mut n = Vec::new();
    for a in rest {
        match a.parse::<f64>() {
            Ok(v) if v.is_finite() => n.push(v),
            _ => return misuse(format!("'{a}' is no number")),
        }
    }
    let (from, step, to) = match n[..] {
        [to] => (1.0, 1.0, to),
        [from, to] => (from, 1.0, to),
        [from, step, to] if step != 0.0 => (from, step, to),
        _ => return misuse("which numbers? Try seq --help"),
    };
    let digits = rest.iter().filter_map(|a| a.split_once('.')).map(|p| p.1.len()).max().unwrap_or(0).min(15);
    let count = ((to - from) / step + 1e-9).floor();
    let mut i = 0.0;
    while i <= count {
        write!(out, "{}{:.digits$}", if i > 0.0 { mark } else { "" }, from + i * step)?;
        i += 1.0;
    }
    if i > 0.0 {
        writeln!(out)?;
    }
    Ok(0)
}

pub fn yes() {
    run("yes", "yes [text]\nWrites a line again and again, until it is stopped.", "*", |o, out| {
        let l = if o.rest.is_empty() { "y".to_owned() } else { o.rest.join(" ") };
        loop {
            writeln!(out, "{l}")?;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::test::{file, tried};

    #[test]
    fn head_and_tail() {
        let f = file("ends", "1\n2\n3\n4\n5");
        assert_eq!(tried(&["-n2", &f], "n:c:", head_with).0, "1\n2\n");
        assert_eq!(tried(&["-2", &f], "n:c:", head_with).0, "1\n2\n");
        assert_eq!(tried(&["-2x", &f], "n:c:", head_with).1, 2);
        assert_eq!(tried(&["-c3", &f], "n:c:", head_with).0, "1\n2");
        assert_eq!(tried(&["-n", "2", &f], "n:c:", tail_with).0, "4\n5");
        assert_eq!(tried(&["-n", "+4", &f], "n:c:", tail_with).0, "4\n5");
        assert_eq!(tried(&["-c", "3", &f], "n:c:", tail_with).0, "4\n5");
        assert_eq!(tried(&["-n0", &f], "n:c:", tail_with).0, "");
        assert_eq!(tried(&["/no/such"], "n:c:", head_with).1, 1);
        std::fs::remove_file(f).unwrap();
    }

    #[test]
    fn wc_counts() {
        let f = file("wc", "one two\nน้ำ\n");
        assert_eq!(tried(&["-l", &f], "lwcm", wc_with).0, format!("2 {f}\n"));
        assert_eq!(tried(&["-m", &f], "lwcm", wc_with).0, format!("12 {f}\n"));
        assert_eq!(tried(&[&f], "lwcm", wc_with).0.split_whitespace().take(3).collect::<Vec<_>>(), ["2", "3", "18"]);
        std::fs::remove_file(f).unwrap();
    }

    #[test]
    fn sort_and_uniq() {
        let f = file("sort", "b 10\na 9\nB 1\na 9\n");
        let sort = |a: &[&str]| tried(&[a, &[f.as_str()]].concat(), "rnuft:k:o:", sort_with).0;
        assert_eq!(sort(&[]), "B 1\na 9\na 9\nb 10\n");
        assert_eq!(sort(&["-u", "-r"]), "b 10\na 9\nB 1\n");
        assert_eq!(sort(&["-n", "-k2", "-u"]), "B 1\na 9\nb 10\n");
        assert_eq!(sort(&["-f"]), "a 9\na 9\nB 1\nb 10\n");
        assert_eq!(tried(&["-k0", &f], "rnuft:k:o:", sort_with).1, 2);
        std::fs::remove_file(f).unwrap();
        let f = file("uniq", "a\na\nb\nA\n");
        assert_eq!(tried(&[&f], "cdui", uniq_with).0, "a\nb\nA\n");
        assert_eq!(tried(&["-c", &f], "cdui", uniq_with).0, "      2 a\n      1 b\n      1 A\n");
        assert_eq!(tried(&["-d", &f], "cdui", uniq_with).0, "a\n");
        assert_eq!(tried(&["-u", &f], "cdui", uniq_with).0, "b\nA\n");
        std::fs::remove_file(f).unwrap();
    }

    #[test]
    fn cut_takes_parts() {
        let f = file("cut", "a:b:c:d\nกขคง\n");
        let cut = |a: &[&str]| tried(&[a, &[f.as_str()]].concat(), "f:c:d:s", cut_with);
        assert_eq!(cut(&["-d:", "-f2,4-"]).0, "b:d\nกขคง\n");
        assert_eq!(cut(&["-d:", "-f-2", "-s"]).0, "a:b\n");
        assert_eq!(cut(&["-c2-3"]).0, ":b\nขค\n");
        for bad in ["-f0", "-f3-2", "-fx", "-f-", "-f1,"] {
            assert_eq!(cut(&[bad]).1, 2, "{bad}");
        }
        std::fs::remove_file(f).unwrap();
    }

    #[test]
    fn tr_changes_characters() {
        let tr = |a: &[&str], text: &str| tried(a, "+cds", |o, out| tr_with(&o, &mut text.as_bytes(), out)).0;
        assert_eq!(tr(&["a-z", "A-Z"], "ab z\n"), "AB Z\n");
        assert_eq!(tr(&["[:lower:]", "[:upper:]"], "héy"), "HéY");
        assert_eq!(tr(&["-d", "aeiou"], "audio"), "d");
        assert_eq!(tr(&["-s", " "], "a   b  c"), "a b c");
        assert_eq!(tr(&["-cd", "0-9"], "a1b22\n"), "122");
        assert_eq!(tr(&[" ", "\\n"], "a b"), "a\nb");
        assert_eq!(tr(&["abc", "x"], "cab-"), "xxx-");
        assert_eq!(tr(&["z-a", "x"], "a"), "");
    }

    #[test]
    fn seq_counts() {
        let seq = |s: &str| tried(&s.split(' ').collect::<Vec<_>>(), "*", seq_with);
        assert_eq!(seq("3").0, "1\n2\n3\n");
        assert_eq!(seq("-s , 5 -2 1").0, "5,3,1\n");
        assert_eq!(seq("0 0.1 0.3").0, "0.0\n0.1\n0.2\n0.3\n");
        assert_eq!(seq("2 1").0, "");
        assert_eq!((seq("x").1, seq("1 0 2").1, seq("nan").1), (2, 2, 2));
    }
}
