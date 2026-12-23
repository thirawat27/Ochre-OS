//! Reads what is to be compared: two texts, two other files, or two folders.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

use rt::fs::{self, File};

use crate::diff::{self, Op};

/// Larger files are only compared byte by byte.
const TEXT: u64 = 8 << 20;
const LINES: usize = 200_000;
/// More are not listed.
const ENTRIES: usize = 20_000;
const DEEPEST: usize = 100;

/// One line of the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Same(usize, usize),
    /// A change, by its number; either side can have nothing there.
    Changed(Option<usize>, Option<usize>, usize),
    /// So many lines that are the same are left out.
    Gap(usize),
}

pub struct Texts {
    pub text: [String; 2],
    /// Where each line is in its text.
    pub lines: [Vec<Range<usize>>; 2],
    pub ops: Vec<Op>,
    /// Characters in the longest line, for moving sideways.
    pub widest: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Differs,
    Same,
    /// It could not be read.
    Closed,
}

pub enum Found {
    Texts(Box<Texts>),
    /// Sizes, and where the first byte is that differs.
    Bytes([u64; 2], Option<u64>),
    /// Names below the two folders, and whether there were too many.
    Folders(Vec<(String, Side)>, bool),
}

/// Why it did not work: a text to show, and the file it is about.
pub type Wrong = (&'static str, String);

/// Compares what is at two paths.
pub fn load(paths: &[String; 2], spaces: bool, stop: &AtomicBool) -> Result<Found, Wrong> {
    let mut stats = Vec::new();
    for p in paths {
        stats.push(fs::stat(p).map_err(|e| (::files::names::why(e), p.clone()))?);
    }
    match (stats[0].is_dir != 0, stats[1].is_dir != 0) {
        (true, true) => return Ok(folders(paths, stop)),
        (false, false) => {}
        _ => return Err(("A file and a folder cannot be compared.", paths[1].clone())),
    }
    let size = [stats[0].size, stats[1].size];
    if size.iter().all(|s| *s <= TEXT) {
        let read = |p: &String| fs::read(p).map_err(|e| (::files::names::why(e), p.clone()));
        let (a, b) = (read(&paths[0])?, read(&paths[1])?);
        if let (Some(a), Some(b)) = (text(a), text(b)) {
            return Ok(Found::Texts(Box::new(texts(a, b, spaces))));
        }
    }
    let first = first_difference(paths, stop).map_err(|e| (::files::names::why(e), paths[0].clone()))?;
    Ok(Found::Bytes(size, first))
}

/// The text in a file, unless it is something else.
fn text(bytes: Vec<u8>) -> Option<String> {
    if bytes.iter().take(8192).any(|b| *b == 0) || bytes.iter().filter(|b| **b == b'\n').count() > LINES {
        return None;
    }
    String::from_utf8(bytes).ok()
}

pub fn texts(a: String, b: String, spaces: bool) -> Texts {
    let (la, lb) = (diff::lines(&a), diff::lines(&b));
    let ops = diff::diff(&la, &lb, spaces);
    let widest = la.iter().chain(&lb).map(|l| l.len()).max().unwrap_or(0);
    let places = |all: &[&str]| {
        let mut at = 0;
        all.iter().map(|l| (at, at += l.len()).0..at).collect::<Vec<_>>()
    };
    let lines = [places(&la), places(&lb)];
    Texts { text: [a, b], lines, ops, widest }
}

/// Reads until a buffer is full or the file ends.
fn fill(f: &File, buf: &mut [u8]) -> Result<usize, isize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..])? {
            0 => break,
            r => n += r,
        }
    }
    Ok(n)
}

/// Where two files begin to differ; the end of the shorter one counts.
fn first_difference(paths: &[String; 2], stop: &AtomicBool) -> Result<Option<u64>, isize> {
    let (a, b) = (File::open_read(&paths[0])?, File::open_read(&paths[1])?);
    let (mut x, mut y) = (vec![0; 1 << 16], vec![0; 1 << 16]);
    let mut at = 0;
    while !stop.load(Ordering::Relaxed) {
        let (n, m) = (fill(&a, &mut x)?, fill(&b, &mut y)?);
        if let Some(i) = x[..n].iter().zip(&y[..m]).position(|(p, q)| p != q) {
            return Ok(Some(at + i as u64));
        }
        at += n.min(m) as u64;
        if n != m {
            return Ok(Some(at));
        }
        if n == 0 {
            break;
        }
    }
    Ok(None)
}

fn folders(paths: &[String; 2], stop: &AtomicBool) -> Found {
    let mut many = false;
    let [a, b] = [&paths[0], &paths[1]].map(|p| {
        let mut all = BTreeMap::new();
        many |= !list(p, "", 0, &mut all, stop);
        all
    });
    let mut names: Vec<&String> = a.keys().chain(b.keys().filter(|k| !a.contains_key(*k))).collect();
    names.sort();
    let mut out = Vec::new();
    for name in names {
        let side = match (a.get(name), b.get(name)) {
            (Some(x), Some(y)) if x == y => match first_difference(&[fs::join(&paths[0], name), fs::join(&paths[1], name)], stop) {
                Ok(None) => Side::Same,
                Ok(Some(_)) => Side::Differs,
                Err(_) => Side::Closed,
            },
            (Some(_), Some(_)) => Side::Differs,
            (Some(_), None) => Side::Left,
            _ => Side::Right,
        };
        out.push((name.clone(), side));
    }
    Found::Folders(out, many)
}

/// All files below a folder with their sizes. Says no when there were too many.
fn list(base: &str, below: &str, depth: usize, out: &mut BTreeMap<String, u64>, stop: &AtomicBool) -> bool {
    let here = if below.is_empty() { base.to_owned() } else { fs::join(base, below) };
    let mut whole = true;
    for d in fs::read_dir(&here).unwrap_or_default() {
        if matches!(d.name(), "." | "..") {
            continue;
        }
        if out.len() >= ENTRIES || stop.load(Ordering::Relaxed) {
            return false;
        }
        let name = if below.is_empty() { d.name().to_owned() } else { format!("{below}/{}", d.name()) };
        if d.is_dir == 0 {
            out.insert(name, d.size);
        } else if depth < DEEPEST && fs::lstat(&fs::join(base, &name)).is_ok_and(|s| s.is_link == 0) {
            whole &= list(base, &name, depth + 1, out, stop);
        }
    }
    whole
}

/// The two lines that stand for each other in a change, of which one is known.
pub fn pair(ops: &[Op], change: usize, a: Option<usize>, b: Option<usize>) -> Option<(usize, usize)> {
    // What is the same and what is not take turns.
    let op = ops.get(change * 2 + usize::from(ops.first()?.same))?;
    let k = a.map(|a| a - op.a.start).or(b.map(|b| b - op.b.start))?;
    (k < op.a.len().min(op.b.len())).then_some((op.a.start + k, op.b.start + k))
}

/// The lines of the view: side by side, or one below the other, and with or without what is the same.
pub fn rows(ops: &[Op], beside: bool, only: bool) -> Vec<Row> {
    const AROUND: usize = 3;
    let mut out = Vec::new();
    let mut change = 0;
    for (i, op) in ops.iter().enumerate() {
        let n = op.a.len();
        if op.same {
            let head = if i == 0 { 0 } else { AROUND };
            let tail = if i + 1 == ops.len() { 0 } else { AROUND };
            let hide = only && n > head + tail + 1;
            let line = |k: usize| Row::Same(op.a.start + k, op.b.start + k);
            if hide {
                out.extend((0..head).map(line));
                out.push(Row::Gap(n - head - tail));
                out.extend((n - tail..n).map(line));
            } else {
                out.extend((0..n).map(line));
            }
        } else if beside {
            let side = |r: &Range<usize>, k: usize| (k < r.len()).then_some(r.start + k);
            out.extend((0..n.max(op.b.len())).map(|k| Row::Changed(side(&op.a, k), side(&op.b, k), change)));
        } else {
            out.extend(op.a.clone().map(|k| Row::Changed(Some(k), None, change)));
            out.extend(op.b.clone().map(|k| Row::Changed(None, Some(k), change)));
        }
        change += usize::from(!op.same);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_for_both_views() {
        let t = texts("1\n2\n3\n4\n5\n6\n7\n8\n9\nx\n".into(), "1\n2\n3\n4\n5\n6\n7\n8\n9\ny\nz\n".into(), true);
        let all = rows(&t.ops, true, false);
        assert_eq!(all.len(), 11);
        assert_eq!(all[9..], [Row::Changed(Some(9), Some(9), 0), Row::Changed(None, Some(10), 0)]);
        assert_eq!(rows(&t.ops, false, false).len(), 12);
        assert_eq!(pair(&t.ops, 0, Some(9), None), Some((9, 9)));
        assert_eq!((pair(&t.ops, 0, None, Some(10)), pair(&t.ops, 1, Some(0), None), pair(&[], 0, Some(0), None)), (None, None, None));
        let only = rows(&t.ops, true, true);
        assert_eq!(only[..2], [Row::Gap(6), Row::Same(6, 6)]);
        assert_eq!(&t.text[1][t.lines[1][10].clone()], "z\n");
        assert_eq!(rows(&texts("a\n".into(), "a\n".into(), true).ops, true, true), [Row::Same(0, 0)]);
        assert!(rows(&texts(String::new(), String::new(), true).ops, true, true).is_empty());
    }

    #[test]
    fn what_is_no_text_is_told_apart() {
        assert_eq!(text(b"abc\n".to_vec()).as_deref(), Some("abc\n"));
        assert!(text(vec![b'a', 0]).is_none() && text(vec![0xff, b'a']).is_none());
        assert!(text(vec![b'\n'; LINES + 1]).is_none());
    }

    #[test]
    fn files_and_folders_are_compared() {
        let all = std::env::temp_dir();
        std::env::set_current_dir(&all).unwrap();
        let base = all.join(format!("ochre-compare-{}", std::process::id()));
        for (name, bytes) in [
            ("a/same", &[0u8, 1][..]),
            ("b/same", &[0, 1]),
            ("a/in/x", &[0, 1, 2]),
            ("b/in/x", &[0, 1, 3]),
            ("a/left", b"l"),
            ("b/right", b"r"),
            ("b/long", &[0, 1, 2, 3]),
        ] {
            let p = base.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        }
        // Paths begin with a slash, on the drive that is the current one.
        let path = base.to_string_lossy().replace('\\', "/");
        let path = path.split_once(':').map_or(path.as_str(), |p| p.1).to_owned();
        let go = |a: &str, b: &str| load(&[format!("{path}/{a}"), format!("{path}/{b}")], true, &AtomicBool::new(false));
        let Ok(Found::Folders(f, false)) = go("a", "b") else { panic!() };
        let f: Vec<_> = f.iter().map(|(n, s)| (n.as_str(), *s)).collect();
        assert_eq!(f, [("in/x", Side::Differs), ("left", Side::Left), ("long", Side::Right), ("right", Side::Right), ("same", Side::Same)]);
        assert!(matches!(go("a/in/x", "b/in/x"), Ok(Found::Bytes([3, 3], Some(2)))));
        assert!(matches!(go("a/in/x", "b/long"), Ok(Found::Bytes([3, 4], Some(3)))));
        assert!(matches!(go("a/same", "b/same"), Ok(Found::Bytes(_, None))));
        assert!(matches!(go("a/left", "b/right"), Ok(Found::Texts(_))));
        assert!(go("a", "b/same").is_err() && go("a/none", "b/same").is_err());
        _ = std::fs::remove_dir_all(base);
    }
}
