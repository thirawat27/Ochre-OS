//! Finds what differs between two lists of lines, and between two lines.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

/// The search for the shortest way gives up after so many changes, since it takes the square of it.
const FAR: usize = 1000;
/// Lines longer than this are not compared by word.
const LONG: usize = 4000;

/// A part of both lists: the same in both, or something else in its place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Op {
    pub a: Range<usize>,
    pub b: Range<usize>,
    pub same: bool,
}

/// The lines with their ends, which count as well.
pub fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// A line without its end.
pub fn bare(line: &str) -> &str {
    let line = line.strip_suffix('\n').unwrap_or(line);
    line.strip_suffix('\r').unwrap_or(line)
}

/// Compares lines. Spaces, also those at the ends, can be left out of it.
pub fn diff(a: &[&str], b: &[&str], spaces: bool) -> Vec<Op> {
    let key = |s| line_key(s, spaces);
    compare(a.iter().copied().map(key), b.iter().copied().map(key))
}

fn line_key(line: &str, spaces: bool) -> Cow<'_, str> {
    if spaces { Cow::Borrowed(line) } else { Cow::Owned(line.split_whitespace().collect::<Vec<_>>().join(" ")) }
}

fn compare<K: std::hash::Hash + Eq>(a: impl Iterator<Item = K>, b: impl Iterator<Item = K>) -> Vec<Op> {
    // Numbers are quicker to compare than texts.
    let mut known = HashMap::new();
    let mut number = |k: K| {
        let next = known.len() as u32;
        *known.entry(k).or_insert(next)
    };
    let a: Vec<u32> = a.map(&mut number).collect();
    let b: Vec<u32> = b.map(&mut number).collect();
    let mut same = Vec::new();
    matches(&a, &b, 0, 0, &mut same);
    let mut out: Vec<Op> = Vec::new();
    let (mut x, mut y) = (0, 0);
    for (i, j, n) in same.into_iter().chain([(a.len(), b.len(), 0)]) {
        if i > x || j > y {
            out.push(Op { a: x..i, b: y..j, same: false });
        }
        match out.last_mut().filter(|o| o.same) {
            Some(o) => (o.a.end, o.b.end) = (i + n, j + n),
            None if n > 0 => out.push(Op { a: i..i + n, b: j..j + n, same: true }),
            None => {}
        }
        (x, y) = (i + n, j + n);
    }
    out
}

/// Pieces that are the same, as the place in both and the length.
type Same = Vec<(usize, usize, usize)>;

fn matches(a: &[u32], b: &[u32], x: usize, y: usize, out: &mut Same) {
    let head = a.iter().zip(b).take_while(|(p, q)| p == q).count();
    let (a, b, x, y) = (&a[head..], &b[head..], x + head, y + head);
    let tail = a.iter().rev().zip(b.iter().rev()).take_while(|(p, q)| p == q).count();
    let (a, b) = (&a[..a.len() - tail], &b[..b.len() - tail]);
    if head > 0 {
        out.push((x - head, y - head, head));
    }
    if !a.is_empty() && !b.is_empty() {
        if let Some(found) = shortest(a, b) {
            out.extend(found.into_iter().map(|(i, j, n)| (x + i, y + j, n)));
        } else {
            // Lines that are once in both hold the two together, and what is between them is small.
            let (mut i, mut j) = (0, 0);
            let fixed = anchors(a, b);
            for (p, q) in &fixed {
                matches(&a[i..*p], &b[j..*q], x + i, y + j, out);
                out.push((x + p, y + q, 1));
                (i, j) = (p + 1, q + 1);
            }
            if !fixed.is_empty() {
                matches(&a[i..], &b[j..], x + i, y + j, out);
            }
        }
    }
    if tail > 0 {
        out.push((x + a.len(), y + b.len(), tail));
    }
}

/// The shortest way from one to the other (the algorithm of Myers), unless it is too far.
fn shortest(a: &[u32], b: &[u32]) -> Option<Same> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    let most = FAR.min(a.len() + b.len());
    // The furthest place on every diagonal, and how it was after each step.
    let mut far = vec![0isize; 2 * most + 3];
    let mid = most as isize + 1;
    let mut trace: Vec<Vec<isize>> = Vec::new();
    for d in 0..=most as isize {
        trace.push(far[(mid - d - 1) as usize..=(mid + d + 1) as usize].to_vec());
        for k in (-d..=d).step_by(2) {
            let at = (mid + k) as usize;
            let mut x = if k == -d || (k != d && far[at - 1] < far[at + 1]) { far[at + 1] } else { far[at - 1] + 1 };
            while x < n && x - k < m && x >= 0 && x - k >= 0 && a[x as usize] == b[(x - k) as usize] {
                x += 1;
            }
            far[at] = x;
            if x >= n && x - k >= m {
                return Some(back(&trace, n, m));
            }
        }
    }
    None
}

/// Goes the way back from the end.
fn back(trace: &[Vec<isize>], mut x: isize, mut y: isize) -> Same {
    let mut out = Same::new();
    for (d, far) in trace.iter().enumerate().rev() {
        let (d, k) = (d as isize, x - y);
        let at = |k: isize| far[(k + d + 1) as usize];
        let from = if k == -d || (k != d && at(k - 1) < at(k + 1)) { k + 1 } else { k - 1 };
        let (px, py) = if d == 0 { (0, 0) } else { (at(from), at(from) - from) };
        // After the one change comes what is the same.
        let start = if d == 0 {
            0
        } else if from == k + 1 {
            px
        } else {
            px + 1
        };
        if x > start {
            out.push((start as usize, (start - k) as usize, (x - start) as usize));
        }
        (x, y) = (px, py);
    }
    out.reverse();
    out
}

/// Lines that are exactly once in both, as many as are in the same order.
fn anchors(a: &[u32], b: &[u32]) -> Vec<(usize, usize)> {
    let mut seen: HashMap<u32, (u32, usize, u32, usize)> = HashMap::new();
    for (i, k) in a.iter().enumerate() {
        let s = seen.entry(*k).or_default();
        (s.0, s.1) = (s.0 + 1, i);
    }
    for (j, k) in b.iter().enumerate() {
        if let Some(s) = seen.get_mut(k) {
            (s.2, s.3) = (s.2 + 1, j);
        }
    }
    let mut both: Vec<(usize, usize)> = seen.into_values().filter(|s| s.0 == 1 && s.2 == 1).map(|s| (s.1, s.3)).collect();
    both.sort_unstable();
    // The longest row that goes up, by the lowest end of every length.
    let mut ends: Vec<usize> = Vec::new();
    let mut before = vec![usize::MAX; both.len()];
    for i in 0..both.len() {
        let at = ends.partition_point(|e| both[*e].1 < both[i].1);
        if at > 0 {
            before[i] = ends[at - 1];
        }
        if at == ends.len() { ends.push(i) } else { ends[at] = i }
    }
    let mut out = Vec::new();
    let mut i = ends.last().copied().unwrap_or(usize::MAX);
    while i != usize::MAX {
        out.push(both[i]);
        i = before[i];
    }
    out.reverse();
    out
}

/// The parts of two lines that differ. Nothing for lines that have little in common, where marks
/// would only be noise.
pub fn words(a: &str, b: &str) -> Option<[Vec<Range<usize>>; 2]> {
    if a.len() > LONG || b.len() > LONG {
        return None;
    }
    let (ta, tb) = (tokens(a), tokens(b));
    let ops = compare(ta.iter().map(|t| &a[t.clone()]), tb.iter().map(|t| &b[t.clone()]));
    let mut out = [Vec::new(), Vec::new()];
    let mut common = 0;
    for op in ops {
        if op.same {
            common += a[ta[op.a.start].start..ta[op.a.end - 1].end].trim().len();
            continue;
        }
        for (side, part, tokens) in [(0, op.a, &ta), (1, op.b, &tb)] {
            if !part.is_empty() {
                join(&mut out[side], tokens[part.start].start..tokens[part.end - 1].end);
            }
        }
    }
    (common * 4 >= a.trim().len().max(b.trim().len())).then_some(out)
}

/// Adds a part, to the one before if they touch.
fn join(all: &mut Vec<Range<usize>>, part: Range<usize>) {
    match all.last_mut() {
        Some(l) if l.end == part.start => l.end = part.end,
        _ => all.push(part),
    }
}

/// Words, spaces, and every other character on its own, as Thai has no spaces between words.
fn tokens(s: &str) -> Vec<Range<usize>> {
    let kind = |c: char| {
        if c.is_ascii_alphanumeric() || c == '_' {
            1
        } else if c.is_whitespace() {
            2
        } else {
            0
        }
    };
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut last = 0;
    for (i, c) in s.char_indices() {
        let k = kind(c);
        match out.last_mut() {
            Some(l) if k != 0 && k == last => l.end = i + c.len_utf8(),
            _ => out.push(i..i + c.len_utf8()),
        }
        last = k;
    }
    out
}

/// The differences as a text that other programs can apply.
pub fn unified(names: [&str; 2], a: &[&str], b: &[&str], ops: &[Op]) -> String {
    const AROUND: usize = 3;
    let mut out = String::new();
    let changes: Vec<&Op> = ops.iter().filter(|o| !o.same).collect();
    if changes.is_empty() {
        return out;
    }
    out += &format!("--- {}\n+++ {}\n", names[0], names[1]);
    let mut i = 0;
    while i < changes.len() {
        let mut end = i + 1;
        while end < changes.len() && changes[end].a.start - changes[end - 1].a.end <= 2 * AROUND {
            end += 1;
        }
        let (first, last) = (changes[i], changes[end - 1]);
        let lead = first.a.start.min(AROUND).min(first.b.start);
        let trail = (a.len() - last.a.end).min(AROUND).min(b.len() - last.b.end);
        let (ra, rb) = (first.a.start - lead..last.a.end + trail, first.b.start - lead..last.b.end + trail);
        // Of nothing, the line before it is named.
        let place = |r: &Range<usize>| format!("{},{}", r.start + usize::from(!r.is_empty()), r.len());
        out += &format!("@@ -{} +{} @@\n", place(&ra), place(&rb));
        let mut put = |sign: char, line: &str| {
            out.push(sign);
            out += line;
            if !line.ends_with('\n') {
                out += "\n\\ No newline at end of file\n";
            }
        };
        let mut at = ra.start;
        for c in &changes[i..end] {
            a[at..c.a.start].iter().for_each(|l| put(' ', l));
            a[c.a.clone()].iter().for_each(|l| put('-', l));
            b[c.b.clone()].iter().for_each(|l| put('+', l));
            at = c.a.end;
        }
        a[at..ra.end].iter().for_each(|l| put(' ', l));
        i = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Makes the second list from the first and the operations, and checks that they are in order.
    fn check(a: &[u32], b: &[u32]) -> Vec<Op> {
        let ops = compare(a.iter(), b.iter());
        let (mut x, mut y, mut made) = (0, 0, Vec::new());
        for o in &ops {
            assert_eq!((o.a.start, o.b.start), (x, y));
            assert!(!o.a.is_empty() || !o.b.is_empty());
            if o.same {
                assert_eq!(a[o.a.clone()], b[o.b.clone()]);
            }
            made.extend_from_slice(if o.same { &a[o.a.clone()] } else { &b[o.b.clone()] });
            (x, y) = (o.a.end, o.b.end);
        }
        assert_eq!((x, y, made.as_slice()), (a.len(), b.len(), b));
        assert!(ops.windows(2).all(|w| w[0].same != w[1].same), "{ops:?}");
        ops
    }

    fn changed(ops: &[Op]) -> usize {
        ops.iter().filter(|o| !o.same).map(|o| o.a.len() + o.b.len()).sum()
    }

    #[test]
    fn finds_the_shortest_way() {
        // The example of the paper: five changes.
        let ops = check(&[1, 2, 3, 1, 2, 2, 1], &[3, 2, 1, 2, 1, 3]);
        assert_eq!(changed(&ops), 5);
        assert!(check(&[], &[]).is_empty());
        assert!(check(&[1, 2], &[1, 2])[0].same);
        assert_eq!(check(&[], &[1, 2]), [Op { a: 0..0, b: 0..2, same: false }]);
        assert_eq!(changed(&check(&[1, 2, 3], &[4, 5])), 5);
    }

    #[test]
    fn any_two_lists_work() {
        let mut seed = 7u32;
        let mut next = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % n
        };
        for round in 0..400 {
            let (n, m) = (next(30), next(30));
            let a: Vec<u32> = (0..n).map(|_| next(2 + round % 9)).collect();
            let b: Vec<u32> = (0..m).map(|_| next(2 + round % 9)).collect();
            check(&a, &b);
        }
    }

    #[test]
    fn long_lists_that_differ_much_stay_quick() {
        // Every other line is new: far more changes than are searched for.
        let a: Vec<u32> = (0..60_000).collect();
        let b: Vec<u32> = a.iter().map(|x| if x % 2 == 0 { *x } else { x + 100_000 }).collect();
        assert_eq!(changed(&check(&a, &b)), 60_000);
        // Nothing is in common, and nothing is there once.
        check(&[1, 2].repeat(5000), &[3, 4].repeat(5000));
        check(&[1, 1, 2].repeat(3000), &[2, 1, 2, 2].repeat(3000));
    }

    #[test]
    fn spaces_and_line_ends_count_unless_left_out() {
        let (a, b) = (lines("one  two\r\nend"), lines("one two\nend\n"));
        assert_eq!(changed(&diff(&a, &b, true)), 4);
        assert_eq!(changed(&diff(&a, &b, false)), 0);
        assert_eq!((bare(a[0]), bare(b[1]), bare("\r\n"), bare("")), ("one  two", "end", "", ""));
    }

    #[test]
    fn words_that_differ_are_marked() {
        let (a, b) = ("let size = 10;", "let long_size = 10 ;");
        let [x, y] = words(a, b).unwrap();
        assert_eq!(x.iter().map(|r| &a[r.clone()]).collect::<Vec<_>>(), ["size"]);
        assert_eq!(y.iter().map(|r| &b[r.clone()]).collect::<Vec<_>>(), ["long_size", " "]);
        let [x, y] = words("สวัสดีครับ", "สวัสดีค่ะ").unwrap();
        assert!(!x.is_empty() && !y.is_empty());
        assert!(words("abc", "xyz").is_none() && words(&"a".repeat(LONG + 1), "a").is_none());
        assert_eq!(words("", ""), Some([vec![], vec![]]));
    }

    #[test]
    fn unified_text_is_as_others_write_it() {
        let (a, b) = ("1\n2\n3\n4\n5\n6\n7\n8\n9\n", "1\n2\n3\n4\nfive\n6\n7\n8\n9\nten");
        let (a, b) = (lines(a), lines(b));
        let text = unified(["a", "b"], &a, &b, &diff(&a, &b, true));
        assert_eq!(text, "--- a\n+++ b\n@@ -2,8 +2,9 @@\n 2\n 3\n 4\n-5\n+five\n 6\n 7\n 8\n 9\n+ten\n\\ No newline at end of file\n");
        let new = unified(["a", "b"], &[], &["x\n"], &diff(&[], &["x\n"], true));
        assert_eq!(new, "--- a\n+++ b\n@@ -0,0 +1,1 @@\n+x\n");
        assert!(unified(["a", "b"], &a, &a, &diff(&a, &a, true)).is_empty());
    }
}
