//! Tools that tell something about files (`stat`, `file`, `realpath`), and `mktemp`.

use crate::tool::{Ended, Options, Out, Stop, misuse, open, run, say, tell};
use std::hash::{BuildHasher, RandomState};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

const STAT: &str = "stat [-L] [-c format] file…
Tells size, kind, rights, owner and time of files.
  -L of what a link leads to, not of the link
  -c writes just this: %n name  %s size  %F kind  %a rights as number  %A as letters
     %U owner  %u its number  %g number of the group  %y time of the last change  %Y in seconds
Example: stat -c '%s %n' *.txt";

pub fn stat() {
    run("stat", STAT, "Lc:", |o, out| {
        if o.rest.is_empty() {
            return misuse("which file? Try stat --help");
        }
        // The difference of the clock on the wall to the one that files have.
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_secs());
        let zone = rt::time::local_secs().cast_signed() - now.cast_signed();
        let mut code = 0;
        for name in &o.rest {
            match if o.has('L') { rt::fs::stat(name) } else { rt::fs::lstat(name) } {
                Ok(s) => {
                    let owner = rt::user::name_of(s.uid).unwrap_or_else(|_| s.uid.to_string());
                    let to = if s.is_link != 0 { std::fs::read_link(name).ok().map(|t| t.to_string_lossy().into_owned()) } else { None };
                    writeln!(out, "{}", told(name, &s, &owner, to.as_deref(), zone, o.value('c')))?;
                }
                Err(e) => {
                    out.flush()?;
                    code = tell("stat", &format!("{name}: {}", abi::err::name(e)), 1);
                }
            }
        }
        Ok(code)
    });
}

fn told(name: &str, s: &abi::Stat, owner: &str, to: Option<&str>, zone: i64, format: Option<&str>) -> String {
    let kind = match (s.is_link != 0, s.is_dir != 0, s.size) {
        (true, ..) => "symbolic link",
        (_, true, _) => "directory",
        (.., 0) => "regular empty file",
        _ => "regular file",
    };
    let (y, mo, d, h, mi, sec) = rt::time::civil(s.mtime.saturating_add_signed(zone));
    let time = format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{sec:02}");
    let rights = rt::user::mode_string(s.mode, s.is_dir != 0);
    let Some(format) = format else {
        let to = to.map_or(String::new(), |t| format!(" -> {t}"));
        let short = if s.size < 1024 { String::new() } else { format!(" ({})", crate::files::human(s.size)) };
        let locked = if s.read_only != 0 { ", cannot be written" } else { "" };
        return format!(
            "  File: {name}{to}\n  Size: {} bytes{short}\n  Kind: {kind}{locked}\nRights: {:04o} {rights}\n Owner: {owner} ({}), group {}\nChange: {time}",
            s.size, s.mode, s.uid, s.gid
        );
    };
    let mut new = String::new();
    let mut signs = format.chars();
    while let Some(c) = signs.next() {
        if c != '%' {
            new.push(c);
            continue;
        }
        match signs.next() {
            Some('n') => new.push_str(name),
            Some('s') => new.push_str(&s.size.to_string()),
            Some('F') => new.push_str(kind),
            Some('a') => new.push_str(&format!("{:o}", s.mode)),
            Some('A') => new.push_str(&rights),
            Some('U') => new.push_str(owner),
            Some('u') => new.push_str(&s.uid.to_string()),
            Some('g') => new.push_str(&s.gid.to_string()),
            Some('y') => new.push_str(&time),
            Some('Y') => new.push_str(&s.mtime.to_string()),
            Some('%') => new.push('%'),
            c => new.extend(std::iter::once('%').chain(c)),
        }
    }
    new
}

pub fn file() {
    run(
        "file",
        "file [-bL] file…\nTells what is in files, from what they contain and not from their names.\n  -b without the names   -L of what links lead to",
        "bL",
        file_with,
    );
}

fn file_with(o: Options, out: Out) -> Ended {
    if o.rest.is_empty() {
        return misuse("which file? Try file --help");
    }
    let width = |s: &str| s.chars().map(crate::tool::width_of).sum::<usize>();
    let wide = o.rest.iter().map(|n| width(n)).max().unwrap_or(0);
    let mut code = 0;
    for name in &o.rest {
        let m = if o.has('L') { std::fs::metadata(name) } else { std::fs::symlink_metadata(name) };
        let what = match m {
            _ if name == "-" => contents(name),
            Err(e) => Err(e.into()),
            Ok(m) if m.is_dir() => Ok("directory".into()),
            Ok(m) if m.is_symlink() => std::fs::read_link(name).map(|t| format!("symbolic link to {}", t.display())).map_err(Stop::Io),
            Ok(_) => contents(name),
        };
        let what = what.unwrap_or_else(|e| {
            code = 1;
            match e {
                Stop::Io(e) => format!("cannot be read ({e})"),
                Stop::Say(t, _) => format!("cannot be read ({})", t.strip_prefix(&format!("{name}: ")).unwrap_or(&t)),
            }
        });
        if !o.has('b') {
            write!(out, "{name}: {}", " ".repeat(wide - width(name)))?;
        }
        writeln!(out, "{what}")?;
    }
    Ok(code)
}

fn contents(name: &str) -> Result<String, Stop> {
    let mut d = Vec::new();
    open(name)?.take(64 * 1024).read_to_end(&mut d)?;
    Ok(kind(&d))
}

/// Files that begin with something, or have it at another place.
const KNOWN: [(usize, &[u8], &str); 25] = [
    (0, b"\xff\xd8\xff", "JPEG image"),
    (0, b"%PDF-", "PDF document"),
    (0, b"PK\x03\x04", "Zip archive"),
    (0, b"PK\x05\x06", "Zip archive, empty"),
    (0, b"\x1f\x8b", "gzip compressed data"),
    (0, b"BZh", "bzip2 compressed data"),
    (0, b"\xfd7zXZ\0", "xz compressed data"),
    (0, b"\x28\xb5\x2f\xfd", "zstd compressed data"),
    (0, b"7z\xbc\xaf\x27\x1c", "7-Zip archive"),
    (257, b"ustar", "tar archive"),
    (0, b"SQLite format 3\0", "SQLite database"),
    (0, b"\0\x01\0\0\0", "TrueType font"),
    (0, b"OTTO", "OpenType font"),
    (0, b"wOFF", "WOFF font"),
    (0, b"wOF2", "WOFF2 font"),
    (0, b"\0\0\x01\0", "icon"),
    (0, b"fLaC", "FLAC sound"),
    (0, b"OggS", "Ogg sound or video"),
    (0, b"ID3", "MP3 sound"),
    (4, b"ftyp", "MP4 video or sound"),
    (0, b"\0asm", "WebAssembly program"),
    (0, b"qoif", "QOI image"),
    (0, b"\xff\xfe", "UTF-16 text"),
    (0, b"\xfe\xff", "UTF-16 text"),
    (0, b"MZ\x90\0", "Windows program"),
];

/// What the beginning of a file says.
fn kind(d: &[u8]) -> String {
    let at = |i: usize, s: &[u8]| d.get(i..i + s.len()) == Some(s);
    let big = |i: usize| d.get(i..i + 4).map_or(0, |b| b.iter().fold(0u32, |v, b| v << 8 | u32::from(*b)));
    let little = |i: usize, n: usize| d.get(i..i + n).map_or(0, |b| b.iter().rev().fold(0u32, |v, b| v << 8 | u32::from(*b)));
    if d.is_empty() {
        return "empty".into();
    }
    if at(0, b"\x89PNG\r\n\x1a\n") {
        return format!("PNG image, {} x {}", big(16), big(20));
    }
    if at(0, b"GIF87a") || at(0, b"GIF89a") {
        return format!("GIF image, {} x {}", little(6, 2), little(8, 2));
    }
    if at(0, b"BM") && (40..200).contains(&little(14, 4)) {
        // Above zero the rows go from below to above.
        return format!("BMP image, {} x {}", little(18, 4), little(22, 4).cast_signed().unsigned_abs());
    }
    if at(0, b"\x7fELF") {
        let bits = if at(4, &[2]) { 64 } else { 32 };
        let machine = match little(18, 2) {
            0x3e => "x86-64",
            0xb7 => "AArch64",
            3 => "x86",
            0x28 => "ARM",
            0xf3 => "RISC-V",
            _ => "another processor",
        };
        let what = match little(16, 2) {
            1 => "object file",
            2 => "program",
            3 => "program or shared library",
            _ => "file",
        };
        return format!("ELF {bits}-bit {what}, {machine}");
    }
    if at(0, b"RIFF") {
        return match d.get(8..12) {
            Some(b"WAVE") => format!("WAV sound, channels: {}, {} Hz", little(22, 2), little(24, 4)),
            Some(b"WEBP") => "WebP image".into(),
            Some(b"AVI ") => "AVI video".into(),
            _ => "RIFF data".into(),
        };
    }
    if let Some(k) = KNOWN.iter().find(|k| at(k.0, k.1)) {
        return k.2.into();
    }
    // The last character can be cut in the middle.
    let text = match std::str::from_utf8(d) {
        Ok(t) => t,
        Err(e) if e.error_len().is_none() => std::str::from_utf8(&d[..e.valid_up_to()]).unwrap_or(""),
        Err(_) => "",
    };
    if text.is_empty() || text.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t' | '\x0c' | '\x08' | '\x1b')) {
        return "data".into();
    }
    if let Some(p) = text.strip_prefix("#!") {
        return format!("script for {}", p.lines().next().unwrap_or("").trim());
    }
    let begin: String = text.trim_start_matches('\u{feff}').trim_start().chars().take(500).collect::<String>().to_lowercase();
    let name = if begin.starts_with("<!doctype html") || begin.starts_with("<html") {
        "HTML document, "
    } else if begin.starts_with("<svg") || begin.starts_with("<?xml") && begin.contains("<svg") {
        "SVG image, "
    } else if begin.starts_with("<?xml") {
        "XML document, "
    } else {
        ""
    };
    let ends = if text.contains("\r\n") { ", with CRLF line ends" } else { "" };
    format!("{name}{} text{ends}", if text.is_ascii() { "ASCII" } else { "UTF-8" })
}

const REALPATH: &str = "realpath [-ms] path…
Writes whole paths, without links, . and ..
  -m also if nothing is there   -s leaves links as they are";

pub fn realpath() {
    run("realpath", REALPATH, "ms", realpath_with);
}

fn realpath_with(o: Options, out: Out) -> Ended {
    if o.rest.is_empty() {
        return misuse("which path? Try realpath --help");
    }
    let mut code = 0;
    for name in &o.rest {
        let r = if name.is_empty() { Err(std::io::ErrorKind::NotFound.into()) } else { real(Path::new(name), o.has('m'), o.has('s')) };
        match r {
            Ok(p) => writeln!(out, "{}", p.display())?,
            Err(e) => {
                out.flush()?;
                code = tell("realpath", &format!("{}: {e}", if name.is_empty() { "''" } else { name }), 1);
            }
        }
    }
    Ok(code)
}

fn real(p: &Path, missing: bool, links: bool) -> std::io::Result<PathBuf> {
    if links {
        if !missing {
            std::fs::symlink_metadata(p)?;
        }
        return Ok(tidy(&std::path::absolute(p)?));
    }
    match std::fs::canonicalize(p) {
        Err(e) if missing && e.kind() == std::io::ErrorKind::NotFound => {
            // As far as there is something, and then what was typed.
            let whole = tidy(&std::path::absolute(p)?);
            let found = whole.ancestors().skip(1).find_map(|a| Some((a, std::fs::canonicalize(a).ok()?)));
            Ok(found.map_or_else(|| whole.clone(), |(a, r)| r.join(whole.strip_prefix(a).unwrap_or(&whole))))
        }
        r => r,
    }
}

/// A whole path without `.` and `..`
fn tidy(p: &Path) -> PathBuf {
    let mut new = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => _ = new.pop(),
            Component::CurDir => {}
            c => new.push(c),
        }
    }
    new
}

const MKTEMP: &str = "mktemp [-dq] [-p folder] [name.XXXXXX]
Makes a new empty file that only you can read, and writes its name. The X are replaced.
  -d makes a folder   -p in this folder   -q tells nothing if it does not work
  Without a name it is in /tmp.";

pub fn mktemp() {
    run("mktemp", MKTEMP, "dqp:", |o, out| {
        let made = make(&o).and_then(|p| {
            let name = p.to_string_lossy().into_owned();
            // It is still empty, so nobody saw anything until now.
            if let Err(e) = rt::user::chmod(&name, if o.has('d') { 0o700 } else { 0o600 }) {
                let _ = if o.has('d') { std::fs::remove_dir(&p) } else { std::fs::remove_file(&p) };
                return say(format!("{name}: {}", abi::err::name(e)));
            }
            Ok(name)
        });
        match made {
            Ok(name) => writeln!(out, "{name}").map(|()| 0).map_err(Stop::Io),
            Err(Stop::Say(_, code)) if o.has('q') => Ok(code),
            Err(e) => Err(e),
        }
    });
}

fn make(o: &Options) -> Result<PathBuf, Stop> {
    let (name, folder) = match &o.rest[..] {
        [] => ("tmp.XXXXXXXXXX", Some(o.value('p').map_or_else(std::env::temp_dir, PathBuf::from))),
        [n] => (n.as_str(), o.value('p').map(PathBuf::from)),
        _ => return misuse("only one name, please"),
    };
    // The last row of X; an ending can follow it.
    let end = name.rfind('X').map_or(0, |i| i + 1);
    let start = name[..end].trim_end_matches('X').len();
    if end - start < 3 {
        return misuse("the name needs at least three X, like note.XXXXXX");
    }
    let random = RandomState::new();
    for turn in 0..100u32 {
        let new: String = (start..end).map(|i| char::from(b"abcdefghijklmnopqrstuvwxyz0123456789"[(random.hash_one((turn, i)) % 36) as usize])).collect();
        let name = format!("{}{new}{}", &name[..start], &name[end..]);
        let p = folder.as_ref().map_or_else(|| PathBuf::from(&name), |f| f.join(&name));
        // Only what was not there before is good: another program could have put a link there.
        let r = if o.has('d') { std::fs::create_dir(&p) } else { std::fs::OpenOptions::new().write(true).create_new(true).open(&p).map(drop) };
        match r {
            Ok(()) => return Ok(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return say(format!("{}: {e}", p.display())),
        }
    }
    say("no free name was found")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::test::{file as made, tried};

    #[test]
    fn stat_tells_all() {
        let s = abi::Stat { size: 2048, mtime: 86400, uid: 1000, gid: 7, mode: 0o640, ..Default::default() };
        let t = told("a.txt", &s, "me", None, 3600, None);
        assert_eq!(
            t,
            "  File: a.txt\n  Size: 2048 bytes (2.0K)\n  Kind: regular file\nRights: 0640 -rw-r-----\n Owner: me (1000), group 7\nChange: 1970-01-02 01:00:00"
        );
        assert_eq!(told("a", &s, "me", None, 0, Some("%n|%s|%F|%a|%U|%u|%g|%Y|%%|%q|%")), "a|2048|regular file|640|me|1000|7|86400|%|%q|%");
        assert!(told("l", &abi::Stat { is_link: 1, ..s }, "me", Some("x"), 0, None).contains("l -> x\n"));
        assert!(told("l", &abi::Stat { is_dir: 1, ..s }, "me", None, 0, None).contains("directory"));
    }

    #[test]
    fn kinds_are_known() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x01\0\0\0\0\x20".to_vec();
        let mut tar = vec![b'a'; 257];
        tar.extend(b"ustar\0");
        for (d, want) in [
            (&png[..], "PNG image, 256 x 32"),
            (b"", "empty"),
            (b"hello\n", "ASCII text"),
            (b"a\r\nb", "ASCII text, with CRLF line ends"),
            ("ไทย".as_bytes(), "UTF-8 text"),
            (&"ไทย".as_bytes()[..8], "UTF-8 text"),
            (b"#!/bin/sh\nls", "script for /bin/sh"),
            (b"<!DOCTYPE html><p>", "HTML document, ASCII text"),
            (b"<?xml version='1.0'?>\n<svg/>", "SVG image, ASCII text"),
            (b"\xff\x01\x02", "data"),
            (b"a\0b", "data"),
            (b"MZ is a text", "ASCII text"),
            (&tar, "tar archive"),
            (b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0\x02\0\x3e\0", "ELF 64-bit program, x86-64"),
            (b"GIF89a\x02\0\x03\0", "GIF image, 2 x 3"),
        ] {
            assert_eq!(kind(d), want);
        }
        // Cut anywhere it must not fail.
        while png.pop().is_some() {
            kind(&png);
        }
        let f = made("file", "hi\n");
        assert_eq!(tried(&["-b", &f], "bL", file_with), ("ASCII text\n".into(), 0));
        assert_eq!(tried(&[&f], "bL", file_with).0, format!("{f}: ASCII text\n"));
        assert_eq!(tried(&["/no/such"], "bL", file_with).1, 1);
        std::fs::remove_file(f).unwrap();
    }

    #[test]
    fn paths_get_whole() {
        let f = made("real", "");
        let p = Path::new(&f);
        let folder = p.parent().unwrap();
        let want = std::fs::canonicalize(p).unwrap();
        assert_eq!(real(&folder.join(".").join(p.file_name().unwrap()), false, false).unwrap(), want);
        assert!(real(&folder.join("no-such-file"), false, false).is_err() && real(&folder.join("no-such-file"), false, true).is_err());
        assert_eq!(real(&folder.join("no-such/x/../y"), true, false).unwrap(), want.parent().unwrap().join("no-such").join("y"));
        assert_eq!(tidy(Path::new("/a/./b/../../../c")), Path::new("/c"));
        assert_eq!((tried(&[""], "ms", realpath_with).1, tried(&[], "ms", realpath_with).1), (1, 2));
        std::fs::remove_file(f).unwrap();
    }

    #[test]
    fn new_files_have_new_names() {
        let make = |a: &[&str]| make(&Options::read(a.iter().map(|s| (*s).to_owned()), "dqp:").unwrap());
        let base = std::env::temp_dir().to_string_lossy().into_owned();
        let (a, b) = (make(&["-p", &base, "tools-XXXXXX.txt"]).unwrap(), make(&["-dp", &base, "tools-XXXXXX.txt"]).unwrap());
        assert!(a.is_file() && b.is_dir() && a != b);
        let name = a.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("tools-") && name.ends_with(".txt") && name.len() == 16 && !name.contains('X'));
        std::fs::remove_file(a).unwrap();
        std::fs::remove_dir(b).unwrap();
        assert!(make(&["aXX"]).is_err() && make(&["-p", "/no/such", "aXXX"]).is_err() && make(&["a", "b"]).is_err());
    }
}
