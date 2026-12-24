//! `dd`: copies a part of a file in blocks.

use crate::files::human;
use crate::tool::{Ended, Options, Out, Stop, misuse, run, say};
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::time::Instant;

const DD: &str = "dd [if=file] [of=file] [bs=size] [count=n] [skip=n] [seek=n] [conv=notrunc,fsync] [status=none]
Copies in blocks, from standard input to standard output if no file is said, and tells how much it was.
  bs= size of a block (512). K, M and G stand for 1024 and so on: bs=4K
  count= so many blocks at most   skip= leaves out blocks of the input   seek= of the output
  conv=notrunc keeps what the output file has after it, fsync waits until all is on the disk
  status=none tells nothing
Example: dd if=/dev/zero of=empty.img bs=1M count=16";

/// The largest block, which has to fit in memory.
const MOST: u64 = 256 << 20;

pub fn dd() {
    run("dd", DD, "*", |o, out| dd_with(o, &mut std::io::stdin().lock(), out, &mut std::io::stderr()));
}

struct Plan {
    from: Option<String>,
    to: Option<String>,
    size: u64,
    count: u64,
    skip: u64,
    seek: u64,
    keep: bool,
    sync: bool,
    quiet: bool,
}

/// A number with a unit: `4K`.
fn amount(s: &str) -> Option<u64> {
    let (digits, times) = match s.char_indices().last()? {
        (i, 'k' | 'K') => (&s[..i], 1 << 10),
        (i, 'M') => (&s[..i], 1 << 20),
        (i, 'G') => (&s[..i], 1 << 30),
        _ => (s, 1),
    };
    digits.bytes().all(|b| b.is_ascii_digit()).then(|| digits.parse::<u64>().ok()?.checked_mul(times))?
}

fn plan(args: &[String]) -> Result<Plan, Stop> {
    let mut p = Plan { from: None, to: None, size: 512, count: u64::MAX, skip: 0, seek: 0, keep: false, sync: false, quiet: false };
    for a in args {
        let Some((name, value)) = a.split_once('=') else { return misuse(format!("'{a}' is not known. Try dd --help")) };
        let number = || amount(value).map_or_else(|| misuse(format!("{name}=: '{value}' is no number that works here")), Ok);
        match name {
            "if" => p.from = Some(value.into()),
            "of" => p.to = Some(value.into()),
            "bs" => p.size = number()?,
            "count" => p.count = number()?,
            "skip" => p.skip = number()?,
            "seek" => p.seek = number()?,
            "conv" => {
                for v in value.split(',') {
                    match v {
                        "notrunc" => p.keep = true,
                        "fsync" => p.sync = true,
                        _ => return misuse(format!("conv=: '{v}' is not known (notrunc or fsync)")),
                    }
                }
            }
            "status" if value == "none" => p.quiet = true,
            "status" => return misuse(format!("status=: '{value}' is not known (none)")),
            _ => return misuse(format!("{name}= is not known. Try dd --help")),
        }
    }
    if p.size == 0 || p.size > MOST {
        return misuse("bs=: a block has from 1 byte to 256M");
    }
    if p.to.is_none() && (p.seek > 0 || p.keep || p.sync) {
        return misuse("seek= and conv= need a file: of=");
    }
    // File positions are signed.
    if [p.skip, p.seek].iter().any(|n| n.checked_mul(p.size).is_none_or(|b| b > i64::MAX as u64)) {
        return misuse("skip= or seek= is too large");
    }
    Ok(p)
}

fn named<T>(name: &str, r: std::io::Result<T>) -> Result<T, Stop> {
    r.or_else(|e| say(format!("{name}: {e}")))
}

fn dd_with(o: Options, stdin: &mut dyn Read, out: Out, notes: &mut dyn Write) -> Ended {
    let p = plan(&o.rest)?;
    let begin = Instant::now();
    let mut file;
    let from: &mut dyn Read = match &p.from {
        Some(name) => {
            file = named(name, File::open(name))?;
            let m = named(name, file.metadata())?;
            if m.is_dir() {
                return say(format!("{name}: is a directory"));
            }
            if m.is_file() && m.len() > 0 {
                named(name, file.seek(SeekFrom::Start(p.skip * p.size)))?;
            } else {
                pass(&mut file, p.skip * p.size)?;
            }
            &mut file
        }
        None => {
            pass(stdin, p.skip * p.size)?;
            stdin
        }
    };
    let (told, done) = match &p.to {
        Some(name) => {
            let same = |a: &str| Some(std::fs::canonicalize(a).ok()? == std::fs::canonicalize(name).ok()?);
            if !p.keep && p.from.as_deref().and_then(same) == Some(true) {
                return misuse(format!("{name} is both input and output, and would be emptied first (conv=notrunc keeps it)"));
            }
            let mut to = named(name, OpenOptions::new().write(true).create(true).truncate(false).open(name))?;
            // What is no real file, like /dev/null, has no size and no place.
            if named(name, to.metadata())?.is_file() && !name.starts_with("/dev/") {
                if !p.keep {
                    named(name, to.set_len(p.seek * p.size))?;
                }
                named(name, to.seek(SeekFrom::Start(p.seek * p.size)))?;
            }
            let (told, mut done) = copy(from, &mut to, &p);
            if done.is_ok() && p.sync {
                done = to.sync_all();
            }
            (told, done.or_else(|e| say(format!("{name}: {e}"))))
        }
        None => {
            let (told, done) = copy(from, out, &p);
            (told, done.and_then(|()| out.flush()).map_err(Stop::Io))
        }
    };
    if !p.quiet {
        let time = begin.elapsed().as_secs_f64();
        let _ = writeln!(notes, "{}+{} blocks in\n{}+{} blocks out", told.read.0, told.read.1, told.written.0, told.written.1);
        let _ = writeln!(notes, "{} bytes ({}) copied, {time:.3} s, {}/s", told.bytes, human(told.bytes), human((told.bytes as f64 / time.max(0.001)) as u64));
    }
    done.map(|()| 0)
}

/// Reads over the beginning of what has no places to go to.
fn pass(from: &mut dyn Read, bytes: u64) -> std::io::Result<()> {
    std::io::copy(&mut from.take(bytes), &mut std::io::sink()).map(drop)
}

/// Whole blocks and shorter ones.
#[derive(Default)]
struct Told {
    read: (u64, u64),
    written: (u64, u64),
    bytes: u64,
}

fn copy(from: &mut dyn Read, to: &mut dyn Write, p: &Plan) -> (Told, std::io::Result<()>) {
    let mut told = Told::default();
    let mut block = Vec::new();
    // The size may be more than there is.
    if block.try_reserve_exact(p.size as usize).is_err() {
        return (told, Err(ErrorKind::OutOfMemory.into()));
    }
    for _ in 0..p.count {
        block.clear();
        // A pipe gives less at a time than was asked for: this goes on until the block is full.
        let read = from.take(p.size).read_to_end(&mut block);
        let whole = block.len() as u64 == p.size;
        let count = |n: &mut (u64, u64)| if whole { n.0 += 1 } else { n.1 += 1 };
        if !block.is_empty() {
            count(&mut told.read);
            if let Err(e) = to.write_all(&block) {
                return (told, Err(e));
            }
            count(&mut told.written);
            told.bytes += block.len() as u64;
        }
        match read {
            Err(e) => return (told, Err(e)),
            Ok(_) if !whole => break,
            Ok(_) => {}
        }
    }
    (told, Ok(()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::test::{file, tried};

    /// What it writes, what it tells, and its result.
    fn dd(args: &[&str], text: &[u8]) -> (String, String, i32) {
        let mut notes = Vec::new();
        let (out, code) = tried(args, "*", |o, out| dd_with(o, &mut &text[..], out, &mut notes));
        (out, String::from_utf8(notes).unwrap(), code)
    }

    #[test]
    fn sizes_are_read() {
        assert_eq!(["7", "4K", "2k", "1M", "3G"].map(amount), [Some(7), Some(4096), Some(2048), Some(1 << 20), Some(3 << 30)]);
        assert_eq!(["", "K", "-1", "+1", "1x", "99999999999999999999", "99999999999G"].map(amount), [None; 7]);
    }

    #[test]
    fn a_part_is_copied() {
        let r = dd(&["bs=4", "skip=1", "count=2"], b"aaaabbbbccccdddd");
        assert_eq!((r.0.as_str(), r.2), ("bbbbcccc", 0));
        assert!(r.1.starts_with("2+0 blocks in\n2+0 blocks out\n8 bytes (8B) copied, "), "{}", r.1);
        assert!(dd(&["bs=4"], b"aaaabb").1.starts_with("1+1 blocks in\n1+1 blocks out\n6 bytes"));
        assert_eq!(dd(&["bs=4", "status=none"], b"aaaabb"), ("aaaabb".into(), String::new(), 0));
        assert_eq!(dd(&["count=0", "status=none"], b"abc").0, "");
        assert_eq!(dd(&["skip=9", "status=none"], b"abc").0, "");
    }

    #[test]
    fn blocks_from_a_pipe_are_whole() {
        /// Gives one byte at a time.
        struct Slow(u8);
        impl Read for Slow {
            fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
                self.0 += 1;
                b[0] = b'a' + self.0;
                Ok(1)
            }
        }
        assert_eq!(tried(&["bs=3", "count=2", "status=none"], "*", |o, out| dd_with(o, &mut Slow(0), out, &mut Vec::new())).0, "bcdefg");
    }

    #[test]
    fn a_file_is_cut_or_kept() {
        let (a, b) = (file("dd-in", "0123456789"), file("dd-out", "abcdefghij"));
        let (from, to) = (format!("if={a}"), format!("of={b}"));
        assert_eq!(dd(&[&from, &to, "bs=2", "skip=1", "seek=2", "count=1", "conv=notrunc,fsync"], b"").2, 0);
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "abcd23ghij");
        assert_eq!(dd(&[&from, &to, "bs=2", "seek=1", "count=1"], b"").2, 0);
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "ab01");
        // The input would be gone before it is read.
        assert_eq!(dd(&[&from, &format!("of={a}")], b"").2, 2);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "0123456789");
        std::fs::remove_file(a).unwrap();
        std::fs::remove_file(b).unwrap();
    }

    #[test]
    fn wrong_words_are_told() {
        for bad in ["x", "bs=0", "bs=x", "bs=1G", "count=-1", "conv=ucase", "status=all", "seek=1", "skip=9999999999G", "ibs=1", "conv=fsync"] {
            assert_eq!(dd(&[bad], b"").2, 2, "{bad}");
        }
        assert_eq!(dd(&["if=/no/such"], b"").2, 1);
    }
}
