//! `tar`, `zip` and `gzip`. The archives are in memory as a whole, as `libs/storage/archive` works.

use crate::tool::{Ended, Options, Out, Stop, misuse, run, say, tell};
use archive::{Limits, NewEntry};
use std::io::Read;
use std::path::Path;

fn bytes(name: &str) -> Result<Vec<u8>, Stop> {
    let mut all = Vec::new();
    crate::tool::open(name)?.read_to_end(&mut all)?;
    Ok(all)
}

/// Files and folders for a new archive, each with all that is in it.
fn gather(names: &[String], but: &str) -> Result<Vec<(String, Vec<u8>, bool, u64)>, Stop> {
    let mut all = Vec::new();
    let mut size = 0;
    let own = std::fs::canonicalize(but).ok();
    for n in names {
        if let Err(e) = std::fs::symlink_metadata(n) {
            return say(format!("{n}: {e}"));
        }
        crate::files::walk(Path::new(n), &mut |p, m| {
            // An archive does not go into itself, and names in it do not begin at the root.
            if own.is_some() && std::fs::canonicalize(p).ok() == own {
                return Ok(false);
            }
            let text = p.to_string_lossy().replace('\\', "/");
            let name = text.trim_start_matches("./").trim_start_matches('/').trim_end_matches('/').to_owned();
            if m.is_symlink() {
                tell("note", &format!("{text} is a link and is left out"), 0);
            } else if !name.is_empty() && name != "." {
                size += if m.is_file() { m.len() } else { 0 };
                if size > Limits::default().max_total {
                    return say("this is too much for one archive (1 GB)");
                }
                let time = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |t| t.as_secs());
                all.push((name, if m.is_dir() { Vec::new() } else { std::fs::read(p)? }, m.is_dir(), time));
            }
            Ok(true)
        })?;
    }
    if all.is_empty() { say("there is nothing to put into it") } else { Ok(all) }
}

fn pack(all: &[(String, Vec<u8>, bool, u64)], zip: bool) -> Result<Vec<u8>, Stop> {
    let items: Vec<NewEntry> = all
        .iter()
        .map(|(name, data, is_dir, mtime)| NewEntry { name, data, is_dir: *is_dir, mtime: *mtime, mode: if *is_dir { 0o755 } else { 0o644 } })
        .collect();
    if zip { archive::write_zip(&items) } else { archive::write_tar(&items) }.or_else(|e| say(e.to_string()))
}

/// Takes files out, or lists them. `libs/storage/archive` has checked that no name leads out of the folder.
fn unpack(name: &str, to: &str, only: &[String], list: bool, tell_names: bool, keep: bool, out: Out) -> Ended {
    let data = bytes(name)?;
    let file = Path::new(name).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let opened = archive::open(&data, &file, Limits::default()).or_else(|e| say(format!("{name}: {e}")))?;
    let wanted = |n: &str| only.is_empty() || only.iter().any(|o| n.strip_prefix(o.trim_end_matches('/')).is_some_and(|r| r.is_empty() || r.starts_with('/')));
    let (mut some, mut code) = (false, 0);
    for (i, e) in opened.entries().iter().enumerate().filter(|(_, e)| wanted(&e.name)) {
        some = true;
        if list && tell_names {
            writeln!(out, "{:>10}  {}", e.size, e.name)?;
        } else if list || tell_names {
            writeln!(out, "{}{}", e.name, if e.is_dir { "/" } else { "" })?;
        }
        if list {
            continue;
        }
        let p = Path::new(to).join(&e.name);
        // A link that is already there could lead elsewhere.
        let mut up = p.parent();
        while let Some(u) = up.filter(|u| *u != Path::new(to) && !u.as_os_str().is_empty()) {
            if std::fs::symlink_metadata(u).is_ok_and(|m| m.is_symlink()) {
                return say(format!("{}: a link is in the way", u.display()));
            }
            up = u.parent();
        }
        let made = if e.is_dir {
            std::fs::create_dir_all(&p)
        } else if keep && p.exists() {
            code = tell("error", &format!("{} is already there (-o replaces it)", p.display()), 1);
            continue;
        } else {
            let data = opened.read(i).or_else(|x| say(format!("{}: {x}", e.name)))?;
            if std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_symlink()) {
                std::fs::remove_file(&p)?;
            }
            p.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&p, data))
        };
        if let Err(x) = made {
            code = tell("error", &format!("{}: {x}", p.display()), 1);
        }
    }
    if some || only.is_empty() { Ok(code) } else { say("this is not in the archive") }
}

const TAR: &str = "tar -c|-x|-t [-zv] -f archive [-C folder] [file…]
Makes (-c), unpacks (-x) or lists (-t) an archive. What kind it is is seen by itself: .tar, .tar.gz,
.tar.xz, .tar.zst, .zip and .7z can be read, .tar and .tar.gz can be made.
  -z with gzip   -v tells the names   -C works in that folder";

pub fn tar() {
    run("tar", TAR, "*", |mut o, out| {
        // The old way to write it is without the first `-`.
        if let Some(a) = o.rest.first_mut().filter(|a| !a.starts_with('-') && a.contains(['c', 'x', 't']) && a.chars().all(|c| "cxtzvf".contains(c))) {
            a.insert(0, '-');
        }
        tar_with(Options::read(o.rest, "cxtzvf:C:")?, out)
    });
}

fn tar_with(o: Options, out: Out) -> Ended {
    if ['c', 'x', 't'].iter().filter(|c| o.has(**c)).count() != 1 {
        return misuse("one of -c, -x and -t is needed. Try tar --help");
    }
    let Some(name) = o.value('f') else { return misuse("which archive? Use -f") };
    if !o.has('c') {
        return unpack(name, o.value('C').unwrap_or("."), &o.rest, o.has('t'), o.has('v'), false, out);
    }
    if let Some(e) = [".xz", ".txz", ".zst", ".tzst", ".7z", ".zip"].iter().find(|e| name.to_ascii_lowercase().ends_with(**e)) {
        return misuse(format!("{e} files can be read but not made here. Try .tar.gz, or zip for .zip"));
    }
    // The name of the archive is meant from the folder where it was typed.
    let target = if name == "-" { None } else { Some(std::path::absolute(name)?) };
    if let Some(d) = o.value('C') {
        std::env::set_current_dir(d).or_else(|e| say(format!("{d}: {e}")))?;
    }
    let all = gather(&o.rest, target.as_ref().map_or("", |t| t.to_str().unwrap_or("")))?;
    let mut data = pack(&all, false)?;
    if o.has('z') || name.ends_with(".gz") || name.ends_with(".tgz") {
        data = archive::gzip(&data);
    }
    let Some(target) = target else {
        out.write_all(&data)?;
        return Ok(0);
    };
    if o.has('v') {
        for f in &all {
            writeln!(out, "{}", f.0)?;
        }
    }
    std::fs::write(&target, data).or_else(|e| say(format!("{name}: {e}")))?;
    Ok(0)
}

pub fn zip() {
    run(
        "zip",
        "zip [-rq] archive.zip file…\nMakes a zip archive. Folders go into it with all that is in them. An archive that is there is replaced.\n  -q tells no names",
        "rq",
        zip_with,
    );
}

fn zip_with(o: Options, out: Out) -> Ended {
    let [name, files @ ..] = &o.rest[..] else { return misuse("which archive? Try zip --help") };
    let name = if Path::new(name).extension().is_none() { format!("{name}.zip") } else { name.clone() };
    let all = gather(files, &name)?;
    std::fs::write(&name, pack(&all, true)?).or_else(|e| say(format!("{name}: {e}")))?;
    if !o.has('q') {
        for f in &all {
            writeln!(out, "  {}", f.0)?;
        }
    }
    Ok(0)
}

pub fn unzip() {
    let help = "unzip [-loq] [-d folder] archive [file…]\nUnpacks an archive (.zip, .7z, or .tar with .gz, .xz or .zst). Files that are there stay as they are.\n  -l only lists   -o replaces files   -q tells no names   -d where to";
    run("unzip", help, "loqd:", unzip_with);
}

fn unzip_with(o: Options, out: Out) -> Ended {
    let [name, only @ ..] = &o.rest[..] else { return misuse("which archive? Try unzip --help") };
    unpack(name, o.value('d').unwrap_or("."), only, o.has('l'), o.has('l') || !o.has('q'), !o.has('o'), out)
}

const GZIP: &str = "gzip [-dkcf] [file…]
Makes files smaller: name.gz takes the place of name.
  -d the other way round   -k keeps the old file   -c to standard output   -f replaces a file";

pub fn gzip() {
    run("gzip", GZIP, "dkcf", |o, out| gzip_with(&o, o.has('d'), out));
}

pub fn gunzip() {
    run(
        "gunzip",
        "gunzip [-kcf] [file…]\nUnpacks what gzip made, and .xz and .zst files.\n  -k keeps the old file   -c to standard output   -f replaces a file",
        "kcf",
        |o, out| gzip_with(&o, true, out),
    );
}

fn gzip_with(o: &Options, back: bool, out: Out) -> Ended {
    let work = |name: &str, d: &[u8]| {
        if back { archive::decompress(d, Limits::default().max_total).or_else(|e| say(format!("{name}: {e}"))) } else { Ok(archive::gzip(d)) }
    };
    if o.rest.is_empty() {
        out.write_all(&work("input", &bytes("-")?)?)?;
        return Ok(0);
    }
    let mut code = 0;
    for name in &o.rest {
        let done = (|| {
            let new = work(name, &bytes(name)?)?;
            if o.has('c') {
                return Ok(out.write_all(&new)?);
            }
            let without = |ends: &[&str]| ends.iter().find_map(|e| name.strip_suffix(e));
            let to = match (back, without(&[".tgz", ".txz", ".tzst"])) {
                (false, _) => format!("{name}.gz"),
                (true, Some(n)) => format!("{n}.tar"),
                (true, None) => without(&[".gz", ".xz", ".zst"])
                    .map_or_else(|| say(format!("{name}: the name does not end with .gz, .xz or .zst")), |n| Ok(n.to_owned()))?,
            };
            if !o.has('f') && Path::new(&to).exists() {
                return say(format!("{to} is already there (-f replaces it)"));
            }
            std::fs::write(&to, new)?;
            // The old one goes only when the new one is complete.
            if !o.has('k') {
                std::fs::remove_file(name)?;
            }
            Ok(())
        })();
        match done {
            Ok(()) => {}
            Err(Stop::Say(t, _)) => code = tell("gzip", &t, 1),
            Err(e) => return Err(e),
        }
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::test::tried;

    #[test]
    fn archives_go_both_ways() {
        let base = std::env::temp_dir().join(format!("tools-pack-{}", std::process::id()));
        std::fs::create_dir_all(base.join("in/sub")).unwrap();
        std::fs::write(base.join("in/sub/x.txt"), "hello ".repeat(100)).unwrap();
        let at = |s: &str| base.join(s).to_string_lossy().replace('\\', "/");
        let list = [("in".to_owned(), vec![], true, 0), ("in/x.txt".to_owned(), b"hello".to_vec(), false, 0)];
        std::fs::write(at("a.tgz"), archive::gzip(&pack(&list, false).unwrap())).unwrap();
        std::fs::write(at("a.zip"), pack(&list, true).unwrap()).unwrap();
        assert_eq!(tried(&["-tf", &at("a.tgz")], "cxtzvf:C:", tar_with), ("in/\nin/x.txt\n".into(), 0));
        assert_eq!(tried(&["-xf", &at("a.tgz"), "-C", &at("t")], "cxtzvf:C:", tar_with).1, 0);
        assert_eq!(std::fs::read(at("t/in/x.txt")).unwrap(), b"hello");
        assert_eq!(tried(&["-xf", &at("a.tgz"), "-C", &at("t"), "nothing"], "cxtzvf:C:", tar_with).1, 1);
        assert_eq!(tried(&["-q", "-d", &at("z"), &at("a.zip")], "loqd:", unzip_with), (String::new(), 0));
        std::fs::write(at("z/in/x.txt"), "mine").unwrap();
        assert_eq!(tried(&["-q", "-d", &at("z"), &at("a.zip")], "loqd:", unzip_with).1, 1);
        assert_eq!(std::fs::read(at("z/in/x.txt")).unwrap(), b"mine");
        assert_eq!(tried(&["-xc", "-f", "x"], "cxtzvf:C:", tar_with).1, 2);

        let f = at("in/sub/x.txt");
        assert_eq!(tried(&[&f], "dkcf", |o, out| gzip_with(&o, false, out)).1, 0);
        assert!(!Path::new(&f).exists());
        assert_eq!(tried(&[&format!("{f}.gz")], "kcf", |o, out| gzip_with(&o, true, out)).1, 0);
        assert_eq!(std::fs::read_to_string(&f).unwrap().len(), 600);
        assert_eq!(tried(&[&f], "kcf", |o, out| gzip_with(&o, true, out)).1, 1);

        // The other kinds are only read.
        let data = |n: &str| concat!(env!("CARGO_MANIFEST_DIR"), "/../../../libs/storage/archive/tests/data/").to_owned() + n;
        for n in ["t.tar.zst", "t.7z"] {
            assert_eq!(tried(&["-xf", &data(n), "-C", &at(&format!("of-{n}"))], "cxtzvf:C:", tar_with), (String::new(), 0));
            assert_eq!(std::fs::read_to_string(at(&format!("of-{n}/t/docs/ไทย.txt"))).unwrap(), "สวัสดี");
        }
        assert_eq!(tried(&["-q", "-d", &at("7"), &data("t.7z"), "t/hello.txt"], "loqd:", unzip_with), (String::new(), 0));
        assert_eq!(std::fs::read(at("7/t/hello.txt")).unwrap().len(), 600);
        assert_eq!(tried(&["-cf", &at("new.tar.xz"), &f], "cxtzvf:C:", tar_with).1, 2);
        std::fs::copy(data("t.tar.zst"), at("t.tar.zst")).unwrap();
        assert_eq!(tried(&[&at("t.tar.zst")], "kcf", |o, out| gzip_with(&o, true, out)).1, 0);
        assert!(!Path::new(&at("t.tar.zst")).exists());
        assert_eq!(tried(&["-tf", &at("t.tar"), "t/empty"], "cxtzvf:C:", tar_with), ("t/empty\n".into(), 0));
        std::fs::remove_dir_all(base).unwrap();
    }
}
