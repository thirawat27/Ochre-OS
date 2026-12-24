//! More tools for text: `rev`, `tac`, `strings`, `nl`, `paste`, `fold`, `shuf` and `split`.

use crate::tool::{Ended, Options, Out, Stop, all_lines, each, line, misuse, open, run, say, width_of};
use std::hash::{BuildHasher, RandomState};
use std::io::{BufRead, Read, Seek, SeekFrom, Write};

pub fn rev() {
    run("rev", "rev [file…]\nWrites every line backwards.\nExample: echo abc | rev", "", rev_with);
}

fn rev_with(o: Options, out: Out) -> Ended {
    let mut buf = Vec::new();
    each("rev", &o.rest, |_, f| {
        while let Some(l) = line(f, &mut buf)? {
            let l = String::from_utf8_lossy(l);
            // Marks above and below stay with their letter.
            let mut all: Vec<&str> = Vec::new();
            let mut from = 0;
            for (i, c) in l.char_indices().skip(1) {
                if width_of(c) > 0 {
                    all.push(&l[from..i]);
                    from = i;
                }
            }
            all.push(&l[from..]);
            all.reverse();
            writeln!(out, "{}", all.concat())?;
        }
        Ok(())
    })
}

pub fn tac() {
    run("tac", "tac [file…]\nWrites the lines of every file from the last to the first.", "", tac_with);
}

fn tac_with(o: Options, out: Out) -> Ended {
    each("tac", &o.rest, |name, f| {
        // A file is read from its end, a piece at a time. What comes through a pipe has to be kept.
        if name != "-"
            && let Ok(mut file) = std::fs::File::open(name)
            && let Ok(len) = file.seek(SeekFrom::End(0))
            && len > 0
        {
            return backwards(&mut file, len, 64 * 1024, out);
        }
        let mut all = Vec::new();
        f.read_to_end(&mut all)?;
        let len = all.len() as u64;
        backwards(&mut std::io::Cursor::new(all), len, 64 * 1024, out)
    })
}

/// Writes the lines of the first `end` bytes, the last one first.
fn backwards(f: &mut (impl Read + Seek), mut end: u64, piece: usize, out: Out) -> Result<(), Stop> {
    // The beginning of what was read, whose line may begin further in front.
    let mut kept: Vec<u8> = Vec::new();
    let mut last = true;
    while end > 0 {
        // Twice as much for a long line, so that it is not moved again and again.
        let n = end.min(piece.max(kept.len()) as u64);
        end -= n;
        f.seek(SeekFrom::Start(end))?;
        let mut all = vec![0; n as usize];
        f.read_exact(&mut all)?;
        let mut look = all.len();
        all.append(&mut kept);
        let mut to = all.len();
        if std::mem::take(&mut last) && all.last() == Some(&b'\n') {
            to -= 1;
            look -= 1;
        }
        while let Some(i) = all[..look].iter().rposition(|b| *b == b'\n') {
            out.write_all(&all[i + 1..to])?;
            out.write_all(b"\n")?;
            (look, to) = (i, i);
        }
        all.truncate(to);
        kept = all;
        if end == 0 {
            out.write_all(&kept)?;
            out.write_all(b"\n")?;
        }
    }
    Ok(())
}

const STRINGS: &str = "strings [-n count] [-t d|x|o] [file…]
Writes the texts that are in files of any kind: rows of letters, digits and signs (ASCII).
  -n only of so many at least (4)   -t begins with the place in the file: d decimal, x base 16, o base 8";

pub fn strings() {
    run("strings", STRINGS, "n:t:", strings_with);
}

fn strings_with(o: Options, out: Out) -> Ended {
    let least = o.number('n', 4usize)?;
    if least == 0 || least > 1 << 20 {
        return misuse("-n: this has to be from 1 to 1048576");
    }
    let base = o.value('t');
    if let Some(b) = base.filter(|b| !matches!(*b, "d" | "x" | "o")) {
        return misuse(format!("-t: '{b}' is not known (d, x or o)"));
    }
    each("strings", &o.rest, |_, f| {
        // Only the beginning of a row is kept, until it is long enough.
        let (mut row, mut long, mut at) = (Vec::new(), false, 0u64);
        loop {
            let piece = f.fill_buf()?;
            let n = piece.len();
            if n == 0 {
                break;
            }
            for b in piece {
                at += 1;
                if !matches!(b, b' '..=b'~' | b'\t') {
                    if std::mem::take(&mut long) {
                        out.write_all(b"\n")?;
                    }
                    row.clear();
                } else if long {
                    out.write_all(&[*b])?;
                } else {
                    row.push(*b);
                    long = row.len() == least;
                    if long {
                        let from = at - least as u64;
                        match base {
                            Some("d") => write!(out, "{from:>7} ")?,
                            Some("x") => write!(out, "{from:>7x} ")?,
                            Some(_) => write!(out, "{from:>7o} ")?,
                            None => {}
                        }
                        out.write_all(&row)?;
                    }
                }
            }
            f.consume(n);
        }
        if long {
            out.write_all(b"\n")?;
        }
        Ok(())
    })
}

const NL: &str = "nl [-b a|t|n] [-v first] [-i step] [-w width] [-s mark] [file…]
Numbers the lines. All files are counted as one.
  -b a numbers all lines, t those that are not empty (if nothing is said), n none
  -v 10 begins with 10   -i 5 goes on in fives   -w width of the numbers (6)   -s what follows them (a tab)";

pub fn nl() {
    run("nl", NL, "b:v:i:w:s:", nl_with);
}

fn nl_with(o: Options, out: Out) -> Ended {
    let which = o.value('b').unwrap_or("t");
    if !matches!(which, "a" | "t" | "n") {
        return misuse(format!("-b: '{which}' is not known (a, t or n)"));
    }
    let (mut n, step, width) = (o.number('v', 1i64)?, o.number('i', 1i64)?, o.number('w', 6usize)?.min(100));
    let mark = o.value('s').unwrap_or("\t");
    let mut buf = Vec::new();
    each("nl", &o.rest, |_, f| {
        while let Some(l) = line(f, &mut buf)? {
            if which == "a" || which == "t" && !l.is_empty() {
                write!(out, "{n:>width$}{mark}")?;
                n = n.saturating_add(step);
            } else if !l.is_empty() {
                write!(out, "{:width$}{mark}", "")?;
            }
            out.write_all(l)?;
            out.write_all(b"\n")?;
        }
        Ok(())
    })
}

const PASTE: &str = "paste [-s] [-d marks] [file…]
Puts the lines of files side by side. - is standard input.
  -d what stands between them, one after the other (a tab, if not said)   -s every file becomes one line
Example: seq 6 | paste - - -   makes three columns";

pub fn paste() {
    run("paste", PASTE, "sd:", |o, out| {
        // Standard input can be more than one column: each takes the next line then.
        let mut names: Vec<&str> = o.rest.iter().map(String::as_str).collect();
        if names.is_empty() {
            names.push("-");
        }
        let mut files: Vec<Box<dyn BufRead>> = Vec::new();
        let mut columns = Vec::new();
        for (i, n) in names.iter().enumerate() {
            match names[..i].iter().position(|m| *m == "-" && m == n) {
                Some(j) => columns.push(columns[j]),
                None => {
                    columns.push(files.len());
                    files.push(open(n)?);
                }
            }
        }
        paste_with(&o, &mut files, &columns, out)
    });
}

/// `columns` says from which of the files each column comes.
fn paste_with(o: &Options, files: &mut [Box<dyn BufRead>], columns: &[usize], out: Out) -> Ended {
    let mut marks: Vec<Option<char>> = Vec::new();
    let mut signs = o.value('d').unwrap_or("\t").chars();
    while let Some(c) = signs.next() {
        marks.push(match c {
            '\\' => match signs.next() {
                Some('n') => Some('\n'),
                Some('t') => Some('\t'),
                Some('0') => None,
                c => c.or(Some('\\')),
            },
            c => Some(c),
        });
    }
    let mark = |i: usize| marks.get(i % marks.len().max(1)).copied().flatten().map(String::from).unwrap_or_default();
    let mut buf = Vec::new();
    if o.has('s') {
        for f in files {
            let mut n = 0;
            while let Some(l) = line(f, &mut buf)? {
                if n > 0 {
                    write!(out, "{}", mark(n - 1))?;
                }
                out.write_all(l)?;
                n += 1;
            }
            writeln!(out)?;
        }
        return Ok(0);
    }
    loop {
        let mut row = Vec::new();
        let mut any = false;
        for (i, c) in columns.iter().enumerate() {
            if i > 0 {
                row.extend(mark(i - 1).bytes());
            }
            if let Some(l) = line(&mut files[*c], &mut buf)? {
                any = true;
                row.append(l);
            }
        }
        if !any {
            return Ok(0);
        }
        row.push(b'\n');
        out.write_all(&row)?;
    }
}

const FOLD: &str = "fold [-s] [-w width] [file…]
Breaks long lines: after 80 columns, if nothing else is said.
  -s only between words, where that is possible
Example: fold -s -w 60 letter.txt";

pub fn fold() {
    run("fold", FOLD, "sw:", fold_with);
}

fn fold_with(o: Options, out: Out) -> Ended {
    let width = o.number('w', 80usize)?;
    if width == 0 {
        return misuse("-w has to be at least 1");
    }
    let wide = |c: char, n: usize| if c == '\t' { 8 - n % 8 } else { width_of(c) };
    let mut buf = Vec::new();
    each("fold", &o.rest, |_, f| {
        while let Some(l) = line(f, &mut buf)? {
            let l = String::from_utf8_lossy(l);
            // Where the row began, how wide it is, and where its last space ends.
            let (mut from, mut n, mut space) = (0, 0, None);
            for (i, c) in l.char_indices() {
                if width_of(c) > 0 && n + wide(c, n) > width && i > from {
                    let to = space.filter(|_| o.has('s')).unwrap_or(i);
                    writeln!(out, "{}", &l[from..to])?;
                    n = l[to..i].chars().fold(0, |n, c| n + wide(c, n));
                    (from, space) = (to, None);
                }
                n += wide(c, n);
                if c == ' ' || c == '\t' {
                    space = Some(i + 1);
                }
            }
            writeln!(out, "{}", &l[from..])?;
        }
        Ok(())
    })
}

const SHUF: &str = "shuf [-r] [-n count] [file]
shuf -e [-n count] word…
shuf -i from-to [-n count]
Writes lines, words or numbers in a random order.
  -n only so many   -r the same one can come again (with -n)
Example: shuf -i 1-6 -n 1   throws a die. Not for secrets.";

pub fn shuf() {
    run("shuf", SHUF, "n:ei:r", |o, out| {
        let random = RandomState::new();
        let mut n = 0u64;
        shuf_with(&o, out, &mut |below| {
            n += 1;
            random.hash_one(n) % below
        })
    });
}

fn shuf_with(o: &Options, out: Out, random: &mut dyn FnMut(u64) -> u64) -> Ended {
    let count = o.number('n', u64::MAX)?;
    if o.has('r') && !o.has('n') {
        return misuse("-r needs a count: use -n");
    }
    let mut code = 0;
    let mut put = |l: &[u8]| out.write_all(l).and_then(|()| out.write_all(b"\n"));
    if let Some(r) = o.value('i') {
        let range = r.split_once('-').and_then(|(a, b)| Some((a.parse::<u64>().ok()?, b.parse::<u64>().ok()?)));
        let Some((a, b)) = range.filter(|(a, b)| a <= b && b - a < u64::MAX) else { return misuse(format!("-i: '{r}' is no range like 1-6")) };
        if !o.rest.is_empty() {
            return misuse("-i takes no files or words");
        }
        let size = b - a + 1;
        if o.has('r') {
            for _ in 0..count {
                put((a + random(size)).to_string().as_bytes())?;
            }
            return Ok(0);
        }
        // Only numbers that changed their place are kept, so a large range needs no memory.
        let mut moved = std::collections::HashMap::new();
        for i in 0..size.min(count) {
            let j = i + random(size - i);
            let here = moved.remove(&i).unwrap_or(i);
            let n = if i == j { here } else { moved.insert(j, here).unwrap_or(j) };
            put((a + n).to_string().as_bytes())?;
        }
        return Ok(0);
    }
    let mut all: Vec<Vec<u8>> = if o.has('e') {
        o.rest.iter().map(|w| w.clone().into_bytes()).collect()
    } else {
        let all;
        (all, code) = all_lines("shuf", &o.rest)?;
        all
    };
    if o.has('r') {
        if all.is_empty() && count > 0 {
            return say("there is nothing to choose from");
        }
        for _ in 0..count {
            put(&all[random(all.len() as u64) as usize])?;
        }
        return Ok(code);
    }
    for i in 0..all.len().min(count.try_into().unwrap_or(usize::MAX)) {
        let j = i + random((all.len() - i) as u64) as usize;
        all.swap(i, j);
        put(&all[i])?;
    }
    Ok(code)
}

const SPLIT: &str = "split [-l lines | -b size] [-d] [-a letters] [file [beginning]]
Cuts a file into pieces xaa, xab, xac and so on: of 1000 lines, if nothing else is said.
  -b by size: 100, 10k, 5M or 1G   -d numbers and not letters: x00, x01   -a so many of them (2)
  The pieces become a whole again with: cat x* > file";

pub fn split() {
    run("split", SPLIT, "l:b:a:d", split_with);
}

/// 10, 10k, 10M or 1G.
fn size(s: &str) -> Option<u64> {
    let (n, unit) = match s.chars().last()? {
        'k' | 'K' => (&s[..s.len() - 1], 1 << 10),
        'M' => (&s[..s.len() - 1], 1 << 20),
        'G' => (&s[..s.len() - 1], 1 << 30),
        _ => (s, 1),
    };
    n.parse::<u64>().ok()?.checked_mul(unit).filter(|n| *n > 0)
}

fn split_with(o: Options, _: Out) -> Ended {
    let (name, begin) = match &o.rest[..] {
        [] => ("-", "x"),
        [n] => (n.as_str(), "x"),
        [n, b] => (n.as_str(), b.as_str()),
        _ => return misuse("only one file, please"),
    };
    let bytes = match o.value('b') {
        Some(b) => Some(size(b).map_or_else(|| misuse(format!("-b: '{b}' is no size like 10k")), Ok)?),
        None => None,
    };
    let (lines, letters) = (o.number('l', 1000u64)?, o.number('a', 2u32)?);
    if lines == 0 {
        return misuse("-l has to be at least 1");
    }
    if !(1..=8).contains(&letters) {
        return misuse("-a goes from 1 to 8");
    }
    if o.has('l') && bytes.is_some() {
        return misuse("either -l or -b, not both");
    }
    let mut from = open(name)?;
    let (first, many) = if o.has('d') { (b'0', 10u64) } else { (b'a', 26) };
    let mut next = (0..many.pow(letters)).map(|n| {
        let end: String = (0..letters).rev().map(|i| char::from(first + (n / many.pow(i) % many) as u8)).collect();
        format!("{begin}{end}")
    });
    let mut file: Option<std::io::BufWriter<std::fs::File>> = None;
    let mut left = 0;
    loop {
        let piece = from.fill_buf()?;
        if left == 0 || piece.is_empty() {
            if let Some(mut f) = file.take() {
                f.flush()?;
            }
            if piece.is_empty() {
                return Ok(0);
            }
            let Some(n) = next.next() else { return say("there are too many pieces: use a larger -a") };
            file = Some(std::io::BufWriter::new(std::fs::File::create(&n).or_else(|e| say::<_>(format!("{n}: {e}")))?));
            left = bytes.unwrap_or(lines);
        }
        let n = if bytes.is_some() {
            let n = piece.len().min(left.try_into().unwrap_or(usize::MAX));
            left -= n as u64;
            n
        } else {
            let end = piece.iter().position(|b| *b == b'\n');
            left -= u64::from(end.is_some());
            end.map_or(piece.len(), |i| i + 1)
        };
        file.as_mut().map_or(Ok(()), |f| f.write_all(&piece[..n])).map_err(Stop::Io)?;
        from.consume(n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::test::{file, tried};

    #[test]
    fn tac_turns_lines_around() {
        for (text, want) in [("a\nbb\n\nc\n", "c\n\nbb\na\n"), ("a\nb", "b\na\n"), ("a", "a\n"), ("\n", "\n"), ("\n\nx\n", "x\n\n\n"), ("", "")] {
            for piece in 1..9 {
                let mut out = Vec::new();
                backwards(&mut std::io::Cursor::new(text), text.len() as u64, piece, &mut out).unwrap();
                assert_eq!(String::from_utf8(out).unwrap(), want, "{text:?} in pieces of {piece}");
            }
        }
        let long = format!("{}\nb\n", "x".repeat(300_000));
        let f = file("tac", &long);
        assert!(tried(&[&f], "", tac_with).0 == format!("b\n{}\n", "x".repeat(300_000)));
        std::fs::remove_file(f).unwrap();
        assert_eq!(tried(&["/no/such"], "", tac_with).1, 1);
    }

    #[test]
    fn strings_are_found() {
        let f = file("strings", "\0\u{1}abc\0hello\tyou\nx\0\0last");
        let s = |a: &[&str]| tried(&[a, &[f.as_str()]].concat(), "n:t:", strings_with);
        assert_eq!(s(&[]), ("hello\tyou\nlast\n".into(), 0));
        assert_eq!(s(&["-3"]).0, "abc\nhello\tyou\nlast\n");
        assert_eq!(s(&["-n9", "-tx"]).0, "      6 hello\tyou\n");
        assert_eq!(s(&["-n5", "-t", "d"]).0, "      6 hello\tyou\n");
        assert_eq!((s(&["-n0"]).1, s(&["-nx"]).1, s(&["-tq"]).1), (2, 2, 2));
        std::fs::remove_file(f).unwrap();
    }

    #[test]
    fn rev_and_nl() {
        let f = file("rev", "abc\n\nน้ำที่\n");
        assert_eq!(tried(&[&f], "", rev_with).0, "cba\n\nที่ำน้\n");
        let nl = |a: &[&str]| tried(&[a, &[f.as_str()]].concat(), "b:v:i:w:s:", nl_with);
        assert_eq!(nl(&[]).0, "     1\tabc\n\n     2\tน้ำที่\n");
        assert_eq!(nl(&["-ba", "-w2", "-s:", "-v9", "-i2"]).0, " 9:abc\n11:\n13:น้ำที่\n");
        assert_eq!(nl(&["-bn"]).0.lines().next().unwrap(), "      \tabc");
        assert_eq!(nl(&["-bx"]).1, 2);
        std::fs::remove_file(f).unwrap();
    }

    #[test]
    fn paste_puts_side_by_side() {
        let paste = |a: &[&str], texts: &[&'static str], columns: &[usize]| {
            let mut files: Vec<Box<dyn BufRead>> = texts.iter().map(|t| Box::new(t.as_bytes()) as Box<dyn BufRead>).collect();
            tried(a, "sd:", |o, out| paste_with(&o, &mut files, columns, out)).0
        };
        let two = ["1\n2\n3\n", "x\ny"];
        assert_eq!(paste(&[], &two, &[0, 1]), "1\tx\n2\ty\n3\t\n");
        assert_eq!(paste(&["-d,;"], &["1\n2\n", "x\n", "p\nq\n"], &[0, 1, 2]), "1,x;p\n2,;q\n");
        assert_eq!(paste(&["-s", "-d+"], &two, &[0, 1]), "1+2+3\nx+y\n");
        assert_eq!(paste(&["-d", ""], &two, &[0, 1]), "1x\n2y\n3\n");
        assert_eq!(paste(&["-d", "\\n\\0"], &two, &[0, 1]), "1\nx\n2\ny\n3\n\n");
        assert_eq!(paste(&["-d "], &["1\n2\n3\n4\n5\n"], &[0, 0, 0]), "1 2 3\n4 5 \n");
        assert_eq!(paste(&[], &[""], &[0]), "");
    }

    #[test]
    fn fold_breaks_lines() {
        let f = file("fold", "abcdefg hi jk\n\nที่นี่กี่\n");
        assert_eq!(tried(&["-w5", &f], "sw:", fold_with).0, "abcde\nfg hi\n jk\n\nที่นี่กี่\n");
        assert_eq!(tried(&["-sw8", &f], "sw:", fold_with).0, "abcdefg \nhi jk\n\nที่นี่กี่\n");
        assert_eq!(tried(&["-w2", &f], "sw:", fold_with).0.lines().last().unwrap(), "กี่");
        assert_eq!(tried(&["-w0", &f], "sw:", fold_with).1, 2);
        std::fs::remove_file(f).unwrap();
    }

    #[test]
    fn shuf_keeps_all() {
        let shuf = |a: &[&str]| tried(a, "n:ei:r", |o, out| shuf_with(&o, out, &mut |n| n - 1));
        assert_eq!(shuf(&["-e", "a", "b", "c"]).0, "c\na\nb\n");
        assert_eq!(shuf(&["-i", "1-9", "-n", "2"]).0, "9\n1\n");
        assert_eq!(shuf(&["-r", "-n3", "-e", "a", "b"]).0, "b\nb\nb\n");
        assert_eq!(shuf(&["-i", "0-99999999999999", "-n1"]).0, "99999999999999\n");
        assert_eq!((shuf(&["-i", "5-1"]).1, shuf(&["-r", "-e", "a"]).1, shuf(&["-i", "1-2", "x"]).1, shuf(&["-rn1", "-e"]).1), (2, 2, 2, 1));
        assert_eq!(shuf(&["-e"]), (String::new(), 0));
        let mut x = 5u64;
        let mut random = |n| {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (x >> 20) % n
        };
        for _ in 0..50 {
            let mut all: Vec<u32> = tried(&["-i", "3-40"], "n:ei:r", |o, out| shuf_with(&o, out, &mut random)).0.lines().map(|l| l.parse().unwrap()).collect();
            all.sort_unstable();
            assert!(all.into_iter().eq(3..=40));
        }
    }

    #[test]
    fn split_makes_pieces() {
        let f = file("split", "1\n2\n3\n4\n5");
        let split = |a: &[&str], begin: &str| {
            let begin = format!("{f}-{begin}-");
            let code = tried(&[a, &[f.as_str(), &begin]].concat(), "l:b:a:d", split_with).1;
            let read = |end: &str| {
                let name = format!("{begin}{end}");
                std::fs::read_to_string(&name).inspect(|_| std::fs::remove_file(&name).unwrap()).ok()
            };
            (["aa", "ab", "ac", "ad", "0", "1"].iter().filter_map(|e| read(e)).collect::<Vec<_>>(), code)
        };
        let want = ["1\n2\n", "3\n4\n", "5"].map(str::to_owned);
        assert_eq!(split(&["-l2"], "l"), (want.to_vec(), 0));
        assert_eq!(split(&["-b", "4"], "b"), (want.to_vec(), 0));
        assert_eq!(split(&["-da1", "-l4"], "d"), (vec!["1\n2\n3\n4\n".into(), "5".into()], 0));
        for bad in [&["-l0"][..], &["-b", "0"], &["-a9"], &["-l1", "-b1"]] {
            assert_eq!(split(bad, "z").1, 2);
        }
        assert_eq!([size("2k"), size("1M"), size("x"), size("99999999999999G"), size("k")], [Some(2048), Some(1 << 20), None, None, None]);
        std::fs::remove_file(f).unwrap();
    }
}
