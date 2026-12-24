//! `backup`: the home folder in one archive on another disk, and back. The work is in
//! `libs/storage/backup`; Settings does the same with a window.

use std::io::Write;

use backup::{Contents, Files, Progress, Stage, System, Wrong};

use crate::tool::{Ended, Options, Out, misuse, run, say, tell};

const HOME: &str = "/home";
/// Names that are told before the rest is only counted.
const MOST: usize = 20;

const HELP: &str = "backup save [place] | look <backup> | restore <backup> [folder]
Saves everything in /home in one file on another disk, such as a USB stick, and brings it back.
  save [place]                 a folder or the name of a new .tar.gz file; without it the only stick
  look <backup>                reads all of it, tells what is in it and whether it is damaged
  restore <backup> [folder]    everything, or only a folder or file such as Documents
  -f, --replace   also puts back what is newer here
  -C, --into dir  puts it into that folder instead of /home, to look at it first
The file is not locked with a password. Accounts, the trash, caches and logs are not in it. Files of
others need 'admin backup …'. Any program for .tar.gz files can open it.";

pub fn backup() {
    run("backup", HELP, "fC: replace=f into=C:", |o, out| {
        let mut words = o.rest.iter().map(String::as_str);
        let (what, first, second) = (words.next(), words.next(), words.next());
        if words.next().is_some() || (what != Some("restore") && (second.is_some() || o.has('f') || o.has('C'))) {
            return misuse("too much is given. Try backup --help");
        }
        match (what, first) {
            (Some("save"), place) => save(&System, place, &backup::places(), out),
            (Some("look"), Some(archive)) => look(&System, archive, out),
            (Some("restore"), Some(archive)) => restore(&System, archive, second, &o, out),
            (Some("look" | "restore"), None) => misuse("which backup?"),
            _ => misuse("say save, look or restore. Try backup --help"),
        }
    });
}

/// Shows how far the work is, for people only.
struct Told(bool, Option<(Stage, u64)>);

impl Told {
    fn new() -> Self {
        Self(rt::pty::is_terminal(2), None)
    }

    fn tell(&mut self, p: Progress) -> bool {
        let now = (p.stage, if p.all > 0 { p.bytes.saturating_mul(100) / p.all } else { p.bytes >> 24 });
        if self.0 && self.1 != Some(now) {
            self.1 = Some(now);
            let what = match p.stage {
                Stage::Saving => "saving",
                Stage::Checking => "checking",
                Stage::Restoring => "restoring",
            };
            let unit = if p.all > 0 { format!("{:3} %", now.1.min(100)) } else { format!("{} MB", p.bytes >> 20) };
            _ = write!(std::io::stderr(), "\r{what} {unit}\x1b[K");
        }
        true
    }
}

impl Drop for Told {
    fn drop(&mut self) {
        if self.1.is_some() {
            _ = write!(std::io::stderr(), "\r\x1b[K");
        }
    }
}

fn full(path: &str) -> Result<String, std::io::Error> {
    let p = std::path::absolute(path)?.to_string_lossy().replace('\\', "/");
    Ok(if p.len() > 1 { p.trim_end_matches('/').to_owned() } else { p })
}

fn size(n: u64) -> String {
    match n {
        0..1024 => format!("{n} bytes"),
        1024..0x10_0000 => format!("{} KB", n >> 10),
        _ => format!("{}.{} MB", n >> 20, ((n & 0xf_ffff) * 10) >> 20),
    }
}

fn names(name: &str, all: &[(String, String)]) {
    for (path, why) in all.iter().take(MOST) {
        tell(name, &format!("{path}: {why}"), 1);
    }
    if all.len() > MOST {
        tell(name, &format!("and {} more", all.len() - MOST), 1);
    }
}

fn save(files: &dyn Files, place: Option<&str>, places: &[String], out: Out) -> Ended {
    let place = match (place, places) {
        (Some(p), _) => full(p)?,
        (None, [one]) => one.clone(),
        (None, []) => return say("there is no other disk. Plug in a USB stick, or say where to save"),
        (None, many) => return say(format!("on which disk? {}", many.join(", "))),
    };
    let to = if files.volume(&place).is_ok() && std::fs::metadata(&place).is_ok_and(|m| m.is_dir()) {
        let (y, m, d, ..) = rt::time::civil(rt::time::local_secs());
        backup::free_name(files, &place, &backup::file_name(y, m, d))
    } else {
        place
    };
    let mut told = Told::new();
    let done = backup::save(files, HOME, &to, &mut |p| told.tell(p));
    drop(told);
    let saved = done.or_else(|e| say(e.to_string()))?;
    names("not saved, or not whole", &saved.troubles);
    let c = &saved.inside;
    writeln!(out, "saved and checked: {} files, {} ({} packed)\n{to}", c.files, size(c.bytes), size(saved.size))?;
    Ok(i32::from(!saved.troubles.is_empty()))
}

fn look(files: &dyn Files, archive: &str, out: Out) -> Ended {
    let mut told = Told::new();
    let done = backup::look(files, &full(archive)?, &mut |p| told.tell(p));
    drop(told);
    let Contents { made, files, bytes, top, .. } = done.or_else(|e| say(e.to_string()))?;
    let (y, m, d, h, min, _) = rt::time::civil(made);
    writeln!(out, "a good backup from {y}-{m:02}-{d:02} {h:02}:{min:02} UTC: {files} files, {}", size(bytes))?;
    for (name, bytes) in &top {
        writeln!(out, "{:>12}  {name}", size(*bytes))?;
    }
    Ok(0)
}

fn restore(files: &dyn Files, archive: &str, only: Option<&str>, o: &Options, out: Out) -> Ended {
    let into = o.value('C').map_or(Ok(HOME.to_owned()), full)?;
    let only = only.map(|p| p.strip_prefix("/home/").unwrap_or(p).trim_start_matches("./"));
    let mut told = Told::new();
    let done = backup::restore(files, &full(archive)?, &into, only, o.has('f'), &mut |p| told.tell(p));
    drop(told);
    let r = done.or_else(|e| say(format!("{e}. Nothing was changed")))?;
    names("not restored", &r.troubles);
    for path in r.kept.iter().take(MOST) {
        writeln!(out, "newer here, so it stays: {path}")?;
    }
    if !r.kept.is_empty() {
        writeln!(out, "{} newer files stay as they are (-f replaces them)", r.kept.len())?;
    }
    if r.owners > 0 {
        writeln!(out, "{} files of others are yours now ('admin backup restore' keeps their owners)", r.owners)?;
    }
    writeln!(out, "restored: {} files, {}", r.files, size(r.bytes))?;
    match r.ended {
        Some(Wrong::Full) => say("the disk is full, so the rest is missing. Make space and restore again"),
        Some(e) => say(format!("{e}. The rest is missing")),
        None => Ok(i32::from(!r.troubles.is_empty())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(f: impl FnOnce(Out) -> Ended) -> Result<(String, i32), String> {
        let mut out = Vec::new();
        match f(&mut out) {
            Ok(code) => Ok((String::from_utf8(out).unwrap(), code)),
            Err(crate::tool::Stop::Say(t, _)) => Err(t),
            Err(crate::tool::Stop::Io(e)) => Err(e.to_string()),
        }
    }

    #[test]
    fn sizes_are_short() {
        assert_eq!([0, 1023, 1024, 0x18_0000, 5 << 30].map(size), ["0 bytes", "1023 bytes", "1 KB", "1.5 MB", "5120.0 MB"]);
    }

    #[test]
    fn it_asks_where_to() {
        let none = text(|o| save(&System, None, &[], o)).unwrap_err();
        assert!(none.contains("USB stick"));
        let two = text(|o| save(&System, None, &["/usb0".into(), "/usb1".into()], o)).unwrap_err();
        assert!(two.contains("/usb0, /usb1"));
    }

    #[test]
    fn what_is_no_backup_is_refused() {
        let f = crate::tool::test::file("no-backup", "text");
        assert!(text(|o| look(&System, &f, o)).unwrap_err().contains("not a backup"));
        assert!(text(|o| restore(&System, &f, None, &Options::default(), o)).unwrap_err().contains("Nothing was changed"));
    }
}
