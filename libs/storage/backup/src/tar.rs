//! tar (POSIX ustar with pax headers) in small parts, only with what a backup needs.

use std::io::{self, Read, Write};

use crate::files::Kind;

const BLOCK: u64 = 512;
/// Largest pax header.
const MOST_PAX: u64 = 64 << 10;
/// What the fields of a ustar header can say.
const MOST_SIZE: u64 = 0o777_7777_7777;
const MOST_ID: u32 = 0o777_7777;

/// What an archive knows of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    /// Without `/` in front and behind, and it leads nowhere else.
    pub path: String,
    pub kind: Kind,
    pub size: u64,
    pub time: u64,
    pub mode: u16,
    pub uid: u32,
    pub gid: u32,
}

fn octal(to: &mut [u8], v: u64) {
    let n = to.len() - 1;
    to[..n].copy_from_slice(format!("{v:0n$o}").as_bytes());
}

fn sum(block: &[u8]) -> u64 {
    block.iter().enumerate().map(|(i, b)| if (148..156).contains(&i) { 32 } else { u64::from(*b) }).sum()
}

fn block(name: &[u8], kind: u8, size: u64, link: &[u8], h: &Head) -> [u8; BLOCK as usize] {
    let mut b = [0; BLOCK as usize];
    let name = &name[..name.len().min(100)];
    b[..name.len()].copy_from_slice(name);
    octal(&mut b[100..108], h.mode.into());
    octal(&mut b[108..116], h.uid.min(MOST_ID).into());
    octal(&mut b[116..124], h.gid.min(MOST_ID).into());
    octal(&mut b[124..136], size);
    octal(&mut b[136..148], h.time.min(MOST_SIZE));
    b[156] = kind;
    let link = &link[..link.len().min(100)];
    b[157..157 + link.len()].copy_from_slice(link);
    b[257..265].copy_from_slice(b"ustar\x0000");
    let all = sum(&b);
    octal(&mut b[148..155], all);
    b[155] = b' ';
    b
}

fn pad(to: &mut dyn Write, size: u64) -> io::Result<()> {
    to.write_all(&[0; BLOCK as usize][..(size.next_multiple_of(BLOCK) - size) as usize])
}

/// Writes what comes before the contents. After those, [`end_file`] has to be called.
pub fn write_head(to: &mut dyn Write, h: &Head) -> io::Result<()> {
    let (kind, link) = match &h.kind {
        Kind::File => (b'0', ""),
        Kind::Folder => (b'5', ""),
        Kind::Link(l) => (b'2', l.as_str()),
        Kind::Other => return Err(io::Error::other("this cannot be in an archive")),
    };
    let name = if h.kind == Kind::Folder { format!("{}/", h.path) } else { h.path.clone() };
    let mut pax = Vec::new();
    let mut add = |key: &str, value: &[u8]| {
        // The number in front counts itself.
        let rest = key.len() + value.len() + 3;
        let mut n = rest + 1;
        while n != rest + n.to_string().len() {
            n = rest + n.to_string().len();
        }
        pax.extend(format!("{n} {key}=").bytes());
        pax.extend(value);
        pax.push(b'\n');
    };
    for (key, v) in [("path", name.as_str()), ("linkpath", link)] {
        if v.len() > 100 || !v.is_ascii() {
            add(key, v.as_bytes());
        }
    }
    if h.size > MOST_SIZE {
        add("size", h.size.to_string().as_bytes());
    }
    for (key, v) in [("uid", h.uid), ("gid", h.gid)] {
        if v > MOST_ID {
            add(key, v.to_string().as_bytes());
        }
    }
    if !pax.is_empty() {
        let size = pax.len() as u64;
        to.write_all(&block(b"pax", b'x', size, b"", h))?;
        to.write_all(&pax)?;
        pad(to, size)?;
    }
    to.write_all(&block(name.as_bytes(), kind, h.size.min(MOST_SIZE), link.as_bytes(), h))
}

pub fn end_file(to: &mut dyn Write, size: u64) -> io::Result<()> {
    pad(to, size)
}

pub fn end(to: &mut dyn Write) -> io::Result<()> {
    to.write_all(&[0; 2 * BLOCK as usize])
}

fn damaged(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

fn number(field: &[u8]) -> io::Result<u64> {
    let text = std::str::from_utf8(field).unwrap_or("?").trim_matches(['\0', ' ']);
    if text.is_empty() { Ok(0) } else { u64::from_str_radix(text, 8).map_err(|_| damaged("a number in it is wrong")) }
}

fn text(field: &[u8]) -> io::Result<String> {
    let end = field.iter().position(|b| *b == 0).unwrap_or(field.len());
    String::from_utf8(field[..end].to_vec()).map_err(|_| damaged("a name in it is no text"))
}

/// Refuses a name that leads out of the folder where it belongs.
fn safe(name: &str) -> io::Result<String> {
    let name = name.strip_suffix('/').unwrap_or(name);
    if name.contains('\0') || name.split('/').any(|p| matches!(p, "" | "." | "..")) {
        return Err(damaged("a name in it leads out of the folder"));
    }
    Ok(name.to_owned())
}

/// Goes through an archive. As [`Read`] it gives the contents of the file that came last.
pub struct Reader<R: Read> {
    from: R,
    /// What is left of the contents, and of the zeros after them.
    left: u64,
    pad: u64,
}

impl<R: Read> Reader<R> {
    pub fn new(from: R) -> Self {
        Self { from, left: 0, pad: 0 }
    }

    fn pass(&mut self, n: u64) -> io::Result<()> {
        if io::copy(&mut (&mut self.from).take(n), &mut io::sink())? == n { Ok(()) } else { Err(io::ErrorKind::UnexpectedEof.into()) }
    }

    pub fn next(&mut self) -> io::Result<Option<Head>> {
        let mut pax: Vec<(String, String)> = Vec::new();
        loop {
            let rest = self.left + self.pad;
            self.pass(rest)?;
            (self.left, self.pad) = (0, 0);
            let mut b = [0; BLOCK as usize];
            self.from.read_exact(&mut b)?;
            if b == [0; BLOCK as usize] {
                return Ok(None);
            }
            if number(&b[148..156])? != sum(&b) || &b[257..262] != b"ustar" {
                return Err(damaged("a header in it is wrong"));
            }
            let mut size = number(&b[124..136])?;
            if b[156] == b'x' {
                if size > MOST_PAX {
                    return Err(damaged("a header in it is too large"));
                }
                let mut all = vec![0; size as usize];
                self.from.read_exact(&mut all)?;
                self.pass(size.next_multiple_of(BLOCK) - size)?;
                pax = records(&all)?;
                continue;
            }
            let of = |key: &str| pax.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
            let big = |key: &str, field: u64| of(key).map_or(Ok(field), |v| v.parse().map_err(|_| damaged("a number in it is wrong")));
            let id = |key, field: &[u8]| u32::try_from(big(key, number(field)?)?).map_err(|_| damaged("a number in it is wrong"));
            size = big("size", size)?;
            let name = match of("path") {
                Some(p) => p.to_owned(),
                None => match text(&b[345..500])? {
                    front if front.is_empty() => text(&b[..100])?,
                    front => format!("{front}/{}", text(&b[..100])?),
                },
            };
            let kind = match b[156] {
                b'0' | 0 => Kind::File,
                b'5' => Kind::Folder,
                b'2' => Kind::Link(of("linkpath").map_or_else(|| text(&b[157..257]), |l| Ok(l.to_owned()))?),
                _ => Kind::Other,
            };
            self.left = size;
            self.pad = size.checked_next_multiple_of(BLOCK).ok_or_else(|| damaged("a number in it is wrong"))? - size;
            // Only files have contents.
            let size = if kind == Kind::File { size } else { 0 };
            let mode = (number(&b[100..108])? & 0o7777) as u16;
            let head = Head { path: safe(&name)?, kind, size, time: number(&b[136..148])?, mode, uid: id("uid", &b[108..116])?, gid: id("gid", &b[116..124])? };
            return Ok(Some(head));
        }
    }

    /// Reads what comes after the last file, so that the checksum of everything is compared.
    pub fn finish(mut self) -> io::Result<()> {
        io::copy(&mut self.from, &mut io::sink()).map(drop)
    }
}

impl<R: Read> Read for Reader<R> {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        let most = to.len().min(usize::try_from(self.left).unwrap_or(usize::MAX));
        if most == 0 {
            return Ok(0);
        }
        let n = self.from.read(&mut to[..most])?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.left -= n as u64;
        Ok(n)
    }
}

/// The lines `length key=value` of a pax header.
fn records(mut all: &[u8]) -> io::Result<Vec<(String, String)>> {
    let mut out = Vec::new();
    while !all.is_empty() {
        let record = (|| {
            let space = all.iter().take(8).position(|b| *b == b' ')?;
            let n: usize = std::str::from_utf8(&all[..space]).ok()?.parse().ok()?;
            let line = std::str::from_utf8(all.get(space + 1..n)?).ok()?.strip_suffix('\n')?;
            let (key, value) = line.split_once('=')?;
            Some((n, key.to_owned(), value.to_owned()))
        })();
        let (n, key, value) = record.ok_or_else(|| damaged("a header in it is wrong"))?;
        out.push((key, value));
        all = &all[n..];
    }
    Ok(out)
}
