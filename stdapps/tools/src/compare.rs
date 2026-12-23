//! `diff`, `cmp` and `comm`: what is different in two files.

use crate::tool::{Ended, Options, Out, Stop, line, misuse, open, run, tell};
use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead, Read};
use std::path::Path;

/// Wrong use and files that cannot be read end with 2; 1 means that they are different.
fn trouble(e: Stop) -> Stop {
    match e {
        Stop::Say(t, _) => Stop::Say(t, 2),
        Stop::Io(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Stop::Say(e.to_string(), 2),
        e => e,
    }
}

const DIFF: &str = "diff [-u | -U lines] [-rNqsaibwB] old new
Tells which lines are different. - is standard input.
  -u with some lines around them, as patches are written   -U 5 with so many
  -r compares folders with all that is in them   -N a file that is missing counts as an empty one
  -q only whether they differ   -s tells as well if they are the same   -a everything is text
  -i capital letters do not matter   -b the amount of space does not matter
  -w no space matters   -B empty lines do not matter
Ends with 0 if they are the same, 1 if they differ, 2 if something went wrong.
Example: diff -u old.txt new.txt > change.patch";

const DIFF_OPTIONS: &str = "uU:rNqsaibwB";

pub fn diff() {
    run("diff", DIFF, DIFF_OPTIONS, |o, out| diff_with(&o, out).map_err(trouble));
}

fn diff_with(o: &Options, out: Out) -> Ended {
    let [a, b] = &o.rest[..] else { return misuse("two files, please. Try diff --help") };
    o.number('U', 3usize)?;
    let is_folder = |p: &str| p != "-" && Path::new(p).is_dir();
    if is_folder(a) && is_folder(b) {
        return folders(a, b, o, 0, out);
    }
    // With a folder the file of the same name in it is meant.
    let inside = |p: &str, other: &str| match Path::new(other).file_name() {
        Some(n) if is_folder(p) => join(p, &n.to_string_lossy()),
        _ => p.to_owned(),
    };
    files(&inside(a, b), &inside(b, a), o, None, out)
}

fn join(folder: &str, name: &str) -> String {
    format!("{}/{name}", folder.trim_end_matches('/'))
}

/// Compares what has the same name in two folders.
fn folders(a: &str, b: &str, o: &Options, depth: usize, out: Out) -> Ended {
    if depth > 200 {
        return misuse(format!("{a}: too many folders in folders"));
    }
    let list = |f: &str| -> Result<BTreeSet<String>, Stop> {
        let names = std::fs::read_dir(f).and_then(|d| d.map(|e| Ok(e?.file_name().to_string_lossy().into_owned())).collect());
        names.or_else(|e: std::io::Error| misuse(format!("{f}: {e}")))
    };
    let (x, y) = (list(a)?, list(b)?);
    let mut code = 0;
    for name in x.union(&y) {
        let (p, q) = (join(a, name), join(b, name));
        let kind = |p: &str| std::fs::symlink_metadata(p).ok();
        code = code.max(match (kind(&p), kind(&q)) {
            (Some(m), Some(n)) if m.is_dir() && n.is_dir() => {
                if o.has('r') {
                    folders(&p, &q, o, depth + 1, out)?
                } else {
                    writeln!(out, "Common subdirectories: {p} and {q}")?;
                    0
                }
            }
            (Some(m), Some(n)) if m.is_symlink() && n.is_symlink() => {
                // Links are compared by where they lead: following them could go round in a circle.
                let same = std::fs::read_link(&p).ok() == std::fs::read_link(&q).ok();
                if !same {
                    writeln!(out, "Symbolic links {p} and {q} differ")?;
                }
                i32::from(!same)
            }
            (Some(m), Some(n)) if m.is_dir() != n.is_dir() => {
                let what = |d| if d { "directory" } else { "regular file" };
                writeln!(out, "File {p} is a {} while file {q} is a {}", what(m.is_dir()), what(n.is_dir()))?;
                1
            }
            (m, n) if m.is_some() && n.is_some() || o.has('N') && m.iter().chain(&n).any(std::fs::Metadata::is_file) => {
                // One that cannot be read does not end it for all others.
                match files(&p, &q, o, Some(depth), out) {
                    Err(Stop::Say(t, _)) => tell("diff", &t, 2),
                    r => r?,
                }
            }
            (m, _) => {
                writeln!(out, "Only in {}: {name}", if m.is_some() { a } else { b })?;
                1
            }
        });
    }
    Ok(code)
}

/// Compares two files. In folders (`within`) it is told which ones they are.
fn files(a: &str, b: &str, o: &Options, within: Option<usize>, out: Out) -> Ended {
    let read = |n: &str| -> Result<Vec<u8>, Stop> {
        let mut d = Vec::new();
        if !(o.has('N') && std::fs::symlink_metadata(n).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) && n != "-") {
            open(n)?.read_to_end(&mut d)?;
        }
        Ok(d)
    };
    let (old, new) = (read(a)?, read(b)?);
    if !o.has('a') && old != new && [&old, &new].iter().any(|d| d[..d.len().min(8192)].contains(&0)) {
        writeln!(out, "Binary files {a} and {b} differ")?;
        return Ok(1);
    }
    let (x, y) = (split(&old), split(&new));
    // Lines are compared as numbers; what is alike has the same one.
    let mut names: HashMap<Vec<u8>, u32> = HashMap::new();
    let mut number = |l: &&[u8]| {
        let n = names.len() as u32;
        *names.entry(plain(l, o)).or_insert(n)
    };
    let (p, q): (Vec<u32>, Vec<u32>) = if old == new { Default::default() } else { (x.iter().map(&mut number).collect(), y.iter().map(&mut number).collect()) };
    let mut all = changes(&p, &q);
    let blank = |l: &[&[u8]]| l.iter().all(|l| l.trim_ascii().is_empty());
    let counts = |c: &Change| !o.has('B') || !blank(&x[c.0..c.1]) || !blank(&y[c.2..c.3]);
    if !all.iter().any(counts) {
        if o.has('s') {
            writeln!(out, "Files {a} and {b} are identical")?;
        }
        return Ok(0);
    }
    if o.has('q') {
        writeln!(out, "Files {a} and {b} differ")?;
        return Ok(1);
    }
    if within.is_some() {
        let letters: String = DIFF_OPTIONS.chars().filter(|c| *c != ':' && *c != 'U' && o.has(*c)).collect();
        let around = o.value('U').map_or(String::new(), |n| format!("-U{n} "));
        writeln!(out, "diff {}{around}{a} {b}", if letters.is_empty() { String::new() } else { format!("-{letters} ") })?;
    }
    if o.has('u') || o.has('U') {
        writeln!(out, "--- {a}\n+++ {b}")?;
        unified(&x, &y, &all, o.number('U', 3)?, &counts, out)?;
        return Ok(1);
    }
    all.retain(counts);
    for (a, b, c, d) in all {
        let range = |from: usize, to: usize| if to > from + 1 { format!("{},{to}", from + 1) } else { to.to_string() };
        let kind = if a == b {
            'a'
        } else if c == d {
            'd'
        } else {
            'c'
        };
        writeln!(out, "{}{kind}{}", range(a, b), range(c, d))?;
        put("< ", &x[a..b], out)?;
        if kind == 'c' {
            writeln!(out, "---")?;
        }
        put("> ", &y[c..d], out)?;
    }
    Ok(1)
}

fn put(mark: &str, lines: &[&[u8]], out: Out) -> std::io::Result<()> {
    for l in lines {
        out.write_all(mark.as_bytes())?;
        out.write_all(l)?;
        if !l.ends_with(b"\n") {
            out.write_all(b"\n\\ No newline at end of file\n")?;
        }
    }
    Ok(())
}

fn unified(x: &[&[u8]], y: &[&[u8]], all: &[Change], around: usize, counts: &dyn Fn(&Change) -> bool, out: Out) -> std::io::Result<()> {
    let mut rest = all;
    while !rest.is_empty() {
        // Changes whose surroundings touch are told together.
        let n = 1 + rest.windows(2).take_while(|w| w[1].0 - w[0].1 <= around.saturating_mul(2)).count();
        let (these, after) = rest.split_at(n);
        rest = after;
        if !these.iter().any(counts) {
            continue;
        }
        let (first, last) = (these[0], these[n - 1]);
        let (before, behind) = (around.min(first.0), around.min(x.len() - last.1));
        let place = |from: usize, to: usize| match to - from {
            0 => format!("{from},0"),
            1 => (from + 1).to_string(),
            n => format!("{},{n}", from + 1),
        };
        writeln!(out, "@@ -{} +{} @@", place(first.0 - before, last.1 + behind), place(first.2 - before, last.3 + behind))?;
        let mut at = first.0 - before;
        for (a, b, c, d) in these {
            put(" ", &x[at..*a], out)?;
            put("-", &x[*a..*b], out)?;
            put("+", &y[*c..*d], out)?;
            at = *b;
        }
        put(" ", &x[at..last.1 + behind], out)?;
    }
    Ok(())
}

/// The lines, each with its end.
fn split(d: &[u8]) -> Vec<&[u8]> {
    d.split_inclusive(|b| *b == b'\n').collect()
}

/// What counts of a line.
fn plain(l: &[u8], o: &Options) -> Vec<u8> {
    if !['i', 'b', 'w'].iter().any(|c| o.has(*c)) {
        return l.to_vec();
    }
    let mut t = String::from_utf8_lossy(l).into_owned();
    if o.has('w') {
        t.retain(|c| !c.is_whitespace());
    } else if o.has('b') {
        let lead = if t.starts_with([' ', '\t']) { " " } else { "" };
        t = format!("{lead}{}", t.split_whitespace().collect::<Vec<_>>().join(" "));
    }
    if o.has('i') { t.to_lowercase() } else { t }.into_bytes()
}

/// Lines from `.0` to `.1` of the old file became lines from `.2` to `.3` of the new one.
type Change = (usize, usize, usize, usize);

fn changes(a: &[u32], b: &[u32]) -> Vec<Change> {
    let mut all: Vec<Change> = Vec::new();
    // Parts that are still to be compared, the first one on top.
    let mut open = vec![(0, a.len(), 0, b.len())];
    while let Some((mut p, mut q, mut r, mut s)) = open.pop() {
        let start = a[p..q].iter().zip(&b[r..s]).take_while(|(a, b)| a == b).count();
        (p, r) = (p + start, r + start);
        let end = a[p..q].iter().rev().zip(b[r..s].iter().rev()).take_while(|(a, b)| a == b).count();
        (q, s) = (q - end, s - end);
        if p == q && r == s {
            continue;
        }
        if let Some(found) = fewest(&a[p..q], &b[r..s]) {
            all.extend(found.into_iter().map(|c| (c.0 + p, c.1 + p, c.2 + r, c.3 + r)));
            continue;
        }
        // There is too much to try all ways: lines that both have once divide it.
        let same = anchors(&a[p..q], &b[r..s]);
        if same.is_empty() {
            all.push((p, q, r, s));
            continue;
        }
        let mut parts = Vec::new();
        let (mut x, mut y) = (p, r);
        for (i, j) in same {
            parts.push((x, p + i, y, r + j));
            (x, y) = (p + i + 1, r + j + 1);
        }
        parts.push((x, q, y, s));
        open.extend(parts.into_iter().rev());
    }
    all
}

/// Lines that are in both exactly once and stand in the same order, as many as there are.
fn anchors(a: &[u32], b: &[u32]) -> Vec<(usize, usize)> {
    let once = |l: &[u32]| {
        let mut at: HashMap<u32, Option<usize>> = HashMap::new();
        l.iter().enumerate().for_each(|(i, x)| _ = at.entry(*x).and_modify(|p| *p = None).or_insert(Some(i)));
        at
    };
    let (p, q) = (once(a), once(b));
    let pairs: Vec<(usize, usize)> = a.iter().enumerate().filter(|(_, x)| p[x].is_some()).filter_map(|(i, x)| Some((i, (*q.get(x)?)?))).collect();
    // The longest row that goes up: `ends` has the lowest end of a row of each length.
    let mut ends: Vec<usize> = Vec::new();
    let mut before = vec![None; pairs.len()];
    for (n, pair) in pairs.iter().enumerate() {
        let k = ends.partition_point(|e| pairs[*e].1 < pair.1);
        before[n] = k.checked_sub(1).map(|k| ends[k]);
        if k == ends.len() { ends.push(n) } else { ends[k] = n }
    }
    let mut row: Vec<_> = std::iter::successors(ends.last().copied(), |n| before[*n]).map(|n| pairs[n]).collect();
    row.reverse();
    row
}

/// The fewest changes (Myers), or `None` if there are so many that it would take too much time and
/// memory.
fn fewest(a: &[u32], b: &[u32]) -> Option<Vec<Change>> {
    const MOST: usize = 2000;
    let (n, m) = (a.len(), b.len());
    if n == 0 || m == 0 {
        return Some(vec![(0, n, 0, m)]);
    }
    let most = (n + m).min(MOST);
    let at = |k: isize| (k + most as isize + 1) as usize;
    let mut far = vec![0usize; 2 * most + 3];
    let mut trace = Vec::new();
    let found = (0..=most as isize).any(|d| {
        trace.push(far[at(-d)..=at(d)].to_vec());
        (-d..=d).step_by(2).any(|k| {
            let mut x = if k == -d || k != d && far[at(k - 1)] < far[at(k + 1)] { far[at(k + 1)] } else { far[at(k - 1)] + 1 };
            let mut y = (x as isize - k) as usize;
            while x < n && y < m && a[x] == b[y] {
                (x, y) = (x + 1, y + 1);
            }
            far[at(k)] = x;
            x >= n && y >= m
        })
    });
    if !found {
        return None;
    }
    // The way back: over what is the same, then one step.
    let (mut x, mut y) = (n, m);
    let mut all: Vec<Change> = Vec::new();
    for d in (1..trace.len() as isize).rev() {
        let old = |k: isize| trace[d as usize][(k + d) as usize];
        let k = x as isize - y as isize;
        let before = if k == -d || k != d && old(k - 1) < old(k + 1) { k + 1 } else { k - 1 };
        let px = old(before);
        let py = (px as isize - before) as usize;
        let same = (x - px).min(y - py);
        (x, y) = (x - same, y - same);
        match all.last_mut() {
            Some(c) if c.0 == x && c.2 == y => (c.0, c.2) = (px, py),
            _ => all.push((px, x, py, y)),
        }
        (x, y) = (px, py);
    }
    all.reverse();
    Some(all)
}

const CMP: &str = "cmp [-sl] [-n bytes] a b
Tells the first byte that is different. - is standard input.
  -s tells nothing: only the result   -l lists all different bytes: place, byte in a, byte in b
  -n compares only so many bytes
Ends with 0 if they are the same, 1 if they differ, 2 if something went wrong.";

pub fn cmp() {
    run("cmp", CMP, "sln:", |o, out| cmp_with(&o, out).map_err(trouble));
}

fn cmp_with(o: &Options, out: Out) -> Ended {
    let [a, b] = &o.rest[..] else { return misuse("two files, please. Try cmp --help") };
    let most = o.number('n', u64::MAX)?;
    let mut x = std::io::BufReader::with_capacity(64 * 1024, open(a)?.take(most));
    let mut y = std::io::BufReader::with_capacity(64 * 1024, open(b)?.take(most));
    let (mut at, mut lines, mut code) = (1u64, 1u64, 0);
    loop {
        let (p, q) = (x.fill_buf()?, y.fill_buf()?);
        let n = p.len().min(q.len());
        if n == 0 {
            if p.len() != q.len() {
                if !o.has('s') {
                    out.flush()?;
                    tell("cmp", &format!("{} ends after byte {}", if p.is_empty() { a } else { b }, at - 1), 1);
                }
                code = 1;
            }
            return Ok(code);
        }
        if p[..n] == q[..n] {
            lines += p[..n].iter().filter(|b| **b == b'\n').count() as u64;
            at += n as u64;
        } else {
            code = 1;
            if o.has('s') {
                return Ok(1);
            }
            for (p, q) in p[..n].iter().zip(&q[..n]) {
                if p != q && !o.has('l') {
                    writeln!(out, "{a} {b} differ: byte {at}, line {lines}")?;
                    return Ok(1);
                }
                if p != q {
                    writeln!(out, "{at:>8} {p:02x} {q:02x}")?;
                }
                lines += u64::from(*p == b'\n');
                at += 1;
            }
        }
        x.consume(n);
        y.consume(n);
    }
}

const COMM: &str = "comm [-123] a b
Compares two sorted files in three columns: only in a, only in b, in both. - is standard input.
  -1, -2, -3 leave out that column
Example: comm -12 a b shows the lines that both have";

pub fn comm() {
    run("comm", COMM, "123", comm_with);
}

fn comm_with(o: Options, out: Out) -> Ended {
    let [a, b] = &o.rest[..] else { return misuse("two files, please. Try comm --help") };
    let (mut x, mut y) = (open(a)?, open(b)?);
    let next = |f: &mut dyn BufRead, last: &mut Option<Vec<u8>>, name: &str| -> Result<(), Stop> {
        let new = line(f, &mut Vec::new())?.map(std::mem::take);
        if new.as_ref().zip(last.as_ref()).is_some_and(|(n, l)| n < l) {
            return Err(Stop::Say(format!("{name} is not sorted. Use sort first"), 1));
        }
        *last = new;
        Ok(())
    };
    let (mut p, mut q) = (None, None);
    next(&mut x, &mut p, a)?;
    next(&mut y, &mut q, b)?;
    loop {
        let (column, l) = match (&p, &q) {
            (None, None) => return Ok(0),
            (Some(l), Some(r)) if l == r => ('3', l),
            (Some(l), r) if r.as_ref().is_none_or(|r| l < r) => ('1', l),
            (_, Some(r)) => ('2', r),
            (Some(l), None) => ('1', l),
        };
        if !o.has(column) {
            let room = ('1'..column).filter(|c| !o.has(*c)).count();
            out.write_all(&b"\t\t"[..room])?;
            out.write_all(l)?;
            out.write_all(b"\n")?;
        }
        if column != '2' {
            next(&mut x, &mut p, a)?;
        }
        if column != '1' {
            next(&mut y, &mut q, b)?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::test::{file, tried};

    fn two(name: &str, a: &str, b: &str, work: impl Fn(&str, &str)) {
        let (a, b) = (file(&format!("{name}-a"), a), file(&format!("{name}-b"), b));
        work(&a, &b);
        std::fs::remove_file(a).unwrap();
        std::fs::remove_file(b).unwrap();
    }

    fn diff(a: &[&str]) -> (String, i32) {
        tried(a, DIFF_OPTIONS, |o, out| diff_with(&o, out).map_err(trouble))
    }

    #[test]
    fn diff_tells_changes() {
        two("diff", "1\n2\n3\n4\n5\n6\n7\n8\n9\n", "1\n2\nx\n4\n5\n6\n7\n9\n10", |a, b| {
            assert_eq!(diff(&[a, b]), ("3c3\n< 3\n---\n> x\n8d7\n< 8\n9a9\n> 10\n\\ No newline at end of file\n".into(), 1));
            let head = format!("--- {a}\n+++ {b}\n");
            let end = "\\ No newline at end of file\n";
            assert_eq!(diff(&["-U1", a, b]).0, format!("{head}@@ -2,3 +2,3 @@\n 2\n-3\n+x\n 4\n@@ -7,3 +7,3 @@\n 7\n-8\n 9\n+10\n{end}"));
            assert_eq!(diff(&["-u", a, b]).0, format!("{head}@@ -1,9 +1,9 @@\n 1\n 2\n-3\n+x\n 4\n 5\n 6\n 7\n-8\n 9\n+10\n{end}"));
            assert_eq!(diff(&["-U0", a, b]).0, format!("{head}@@ -3 +3 @@\n-3\n+x\n@@ -8 +7,0 @@\n-8\n@@ -9,0 +9 @@\n+10\n{end}"));
            assert_eq!(diff(&["-q", a, b]).0, format!("Files {a} and {b} differ\n"));
            assert_eq!(diff(&[a, a]), (String::new(), 0));
            assert_eq!(diff(&["-s", a, a]).0, format!("Files {a} and {a} are identical\n"));
            assert_eq!((diff(&[a, "/no/such"]).1, diff(&[a]).1, diff(&["-Ux", a, a]).1), (2, 2, 2));
        });
        two("diff-w", "a  b\nC\n", "a b \nc\n\n", |a, b| {
            assert_eq!(diff(&["-biB", a, b]).1, 0);
            assert_eq!(diff(&["-wi", a, b]).0, "2a3\n> \n");
        });
        two("diff-e", "", "a\n", |a, b| assert_eq!(diff(&["-u", a, b]).0, format!("--- {a}\n+++ {b}\n@@ -0,0 +1 @@\n+a\n")));
        two("diff-0", "a\0", "b", |a, b| {
            assert!(diff(&[a, b]).0.starts_with("Binary"));
            assert!(diff(&["-a", a, b]).0.starts_with("1c1"));
        });
    }

    #[test]
    fn diff_compares_folders() {
        let base = std::env::temp_dir().join(format!("tools-diff-{}", std::process::id()));
        for (f, t) in
            [("a/same", "1"), ("b/same", "1"), ("a/x", "1\n"), ("b/x", "2\n"), ("a/old", "o\n"), ("b/sub/new", "n\n"), ("a/sub/z", "z\n"), ("b/sub/z", "z\n")]
        {
            let p = base.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        }
        let at = |s: &str| base.join(s).to_string_lossy().into_owned();
        let (a, b) = (at("a"), at("b"));
        assert_eq!(diff(&[&a, &b]), (format!("Only in {a}: old\nCommon subdirectories: {a}/sub and {b}/sub\ndiff {a}/x {b}/x\n1c1\n< 1\n---\n> 2\n"), 1));
        assert_eq!(diff(&["-rq", &a, &b]).0, format!("Only in {a}: old\nOnly in {b}/sub: new\nFiles {a}/x and {b}/x differ\n"));
        assert!(diff(&["-ruN", &a, &b]).0.contains(&format!("diff -urN {a}/old {b}/old\n--- {a}/old\n+++ {b}/old\n@@ -1 +0,0 @@\n-o\n")));
        assert_eq!(diff(&["-r", &a, &a]), (String::new(), 0));
        assert_eq!(diff(&[&format!("{a}/x"), &b]).0, "1c1\n< 1\n---\n> 2\n");
        std::fs::remove_dir_all(base).unwrap();
    }

    /// The length of the longest common row, the slow and sure way.
    fn common(a: &[u32], b: &[u32]) -> usize {
        let mut best = vec![0; b.len() + 1];
        for x in a {
            let mut before = 0;
            for (j, y) in b.iter().enumerate() {
                let old = best[j + 1];
                best[j + 1] = if x == y { before + 1 } else { old.max(best[j]) };
                before = old;
            }
        }
        best[b.len()]
    }

    /// Follows the changes from `a` to `b`. Returns how many lines they have.
    fn follow(a: &[u32], b: &[u32]) -> usize {
        let (mut made, mut at, mut cost) = (Vec::<u32>::new(), 0, 0);
        for (p, q, r, s) in changes(a, b) {
            made.extend(&a[at..p]);
            assert_eq!(made.len(), r);
            made.extend(&b[r..s]);
            (at, cost) = (q, cost + q - p + s - r);
        }
        made.extend(&a[at..]);
        assert!(made == b);
        cost
    }

    #[test]
    fn changes_are_right_and_the_fewest() {
        let mut x = 1u64;
        let mut some = |n: u64| {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (x >> 33) % n
        };
        for _ in 0..5000 {
            let (n, m) = (some(12), some(12));
            let a: Vec<u32> = (0..n).map(|_| some(4) as u32).collect();
            let b: Vec<u32> = (0..m).map(|_| some(4) as u32).collect();
            assert_eq!(follow(&a, &b), a.len() + b.len() - 2 * common(&a, &b), "{a:?} {b:?}");
        }
        // Nothing in common; every other line changed, far too many to try all ways.
        assert_eq!(changes(&(0..5000).collect::<Vec<_>>(), &(5000..10000).collect::<Vec<_>>()), [(0, 5000, 0, 5000)]);
        let a: Vec<u32> = (0..100_000).collect();
        let b: Vec<u32> = a.iter().map(|n| if n % 2 == 0 { *n } else { n + 1_000_000 }).collect();
        assert_eq!(follow(&a, &b), 100_000);
        // The same few lines again and again have no line that is there once.
        let b: Vec<u32> = (0..20_000).map(|_| some(3) as u32).collect();
        follow(&a[..20_000].iter().map(|n| n % 5).collect::<Vec<_>>(), &b);
    }

    #[test]
    fn cmp_finds_the_first_byte() {
        let cmp = |a: &[&str]| tried(a, "sln:", |o, out| cmp_with(&o, out).map_err(trouble));
        two("cmp", "ab\ncd", "ab\nxy!", |a, b| {
            assert_eq!(cmp(&[a, b]), (format!("{a} {b} differ: byte 4, line 2\n"), 1));
            assert_eq!(cmp(&["-l", a, b]), ("       4 63 78\n       5 64 79\n".into(), 1));
            assert_eq!(cmp(&["-s", a, b]), (String::new(), 1));
            assert_eq!((cmp(&["-n3", a, b]).1, cmp(&[a, a]).1, cmp(&[a, "/no/such"]).1), (0, 0, 2));
        });
        let long = "x".repeat(200_000);
        two("cmp-end", &long, &format!("{long}y"), |a, b| assert_eq!(cmp(&[a, b]), (String::new(), 1)));
    }

    #[test]
    fn comm_has_columns() {
        two("comm", "a\nb\nd\n", "b\nc\nd\ne\n", |a, b| {
            assert_eq!(tried(&[a, b], "123", comm_with).0, "a\n\t\tb\n\tc\n\t\td\n\te\n");
            assert_eq!(tried(&["-12", a, b], "123", comm_with).0, "b\nd\n");
            assert_eq!(tried(&["-3", b, a], "123", comm_with).0, "\ta\nc\ne\n");
        });
        two("comm-u", "b\na\n", "", |a, b| assert_eq!(tried(&[a, b], "123", comm_with).1, 1));
    }
}
