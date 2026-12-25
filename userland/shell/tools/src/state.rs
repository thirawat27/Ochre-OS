//! What the system is doing: `free`, `nproc`, `hostname`, `mount`, `sync`, `ss` and `lsof`.

use crate::files::human;
use crate::tool::{Ended, Options, Out, misuse, open, run, say, tell};
use std::collections::HashMap;
use std::io::Read;

/// Rows with every column as wide as it needs.
fn table(rows: &[Vec<String>], out: Out) -> std::io::Result<()> {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let wide: Vec<usize> = (0..columns).map(|i| rows.iter().filter_map(|r| r.get(i)).map(|c| c.chars().count()).max().unwrap_or(0)).collect();
    for r in rows {
        let line: Vec<String> = r.iter().zip(&wide).map(|(c, w)| format!("{c:<w$}")).collect();
        writeln!(out, "{}", line.join("  ").trim_end())?;
    }
    Ok(())
}

fn row<const N: usize>(cells: [&str; N]) -> Vec<String> {
    cells.map(str::to_owned).into()
}

fn no_more(o: &Options, name: &str) -> Result<(), crate::tool::Stop> {
    match o.rest.first() {
        Some(a) => misuse(format!("'{a}' is not known. Try {name} --help")),
        None => Ok(()),
    }
}

pub fn free() {
    let help = "free [-b | -m | -h]\nShows how much memory there is, is used and is free, in KiB.\n  -b in bytes   -m in MiB   -h with a unit";
    run("free", help, "bmh", |o, out| {
        let s = rt::sysinfo();
        free_with(&o, [s.total_mem, s.total_mem.saturating_sub(s.free_mem), s.free_mem, s.kernel_heap], out)
    });
}

fn free_with(o: &Options, memory: [u64; 4], out: Out) -> Ended {
    no_more(o, "free")?;
    let shown = |n: u64| {
        if o.has('h') {
            human(n)
        } else if o.has('b') {
            n.to_string()
        } else {
            (n >> if o.has('m') { 20 } else { 10 }).to_string()
        }
    };
    writeln!(out, "{:<8}{:>14}{:>14}{:>14}{:>14}", "", "total", "used", "free", "kernel")?;
    let [total, used, free, kernel] = memory.map(shown);
    writeln!(out, "{:<8}{total:>14}{used:>14}{free:>14}{kernel:>14}", "Memory:")?;
    Ok(0)
}

pub fn nproc() {
    run("nproc", "nproc\nWrites how many processors the system uses.", "", |o, out| {
        no_more(&o, "nproc")?;
        writeln!(out, "{}", rt::sysinfo().ncpu)?;
        Ok(0)
    });
}

pub fn hostname() {
    run("hostname", "hostname\nWrites the name of this computer. It is always the same: there is no setting for it.", "", |o, out| {
        if !o.rest.is_empty() {
            return misuse("the name of the computer cannot be changed");
        }
        writeln!(out, "ochre")?;
        Ok(0)
    });
}

const MOUNT: &str = "mount [-t kind]
Lists the file systems: what they are on, where they are, their kind, and whether they can be written.
  -t only those of this kind, like ext4
  Disks are mounted by themselves when they are found. That cannot be done by hand.";

pub fn mount() {
    run("mount", MOUNT, "t:", |o, out| {
        if !o.rest.is_empty() {
            return misuse("disks are mounted by themselves, not by hand");
        }
        let mut text = String::new();
        open("/proc/mounts")?.read_to_string(&mut text)?;
        let all: Vec<_> = mounts(&text).into_iter().filter(|m| o.value('t').is_none_or(|t| t == m.kind)).collect();
        for m in &all {
            writeln!(out, "{} on {} type {} ({})", m.source, m.path, m.kind, m.rights)?;
        }
        Ok(i32::from(all.is_empty()))
    });
}

#[derive(Debug, PartialEq)]
struct Mount {
    source: String,
    path: String,
    kind: String,
    rights: String,
}

/// Reads `/proc/mounts`.
fn mounts(text: &str) -> Vec<Mount> {
    let one = |l: &str| {
        let mut w = l.split(' ').map(|w| w.replace("\\040", " "));
        Some(Mount { source: w.next()?, path: w.next()?, kind: w.next()?, rights: w.next()? })
    };
    text.lines().filter_map(one).collect()
}

pub fn sync() {
    let help = "sync [file…]\nWaits until everything that was written is on the disks, or on those with these files.";
    run("sync", help, "", |o, _| {
        let mut names = o.rest;
        let all = names.is_empty();
        if all {
            let mut text = String::new();
            open("/proc/mounts")?.read_to_string(&mut text)?;
            names = mounts(&text).into_iter().filter(|m| m.rights == "rw").map(|m| m.path).collect();
        }
        let mut code = 0;
        for n in &names {
            if let Err(e) = rt::fs::File::open_read(n).and_then(|f| f.sync()) {
                // Nobody has written to a volume that is closed to them, such as /boot.
                if all && [abi::err::EACCES, abi::err::EPERM].contains(&-e) {
                    continue;
                }
                code = tell("sync", &format!("{n}: {}", abi::err::name(e)), 1);
            }
        }
        Ok(code)
    });
}

/// The names of the programs that run.
fn names() -> HashMap<String, String> {
    rt::proc::ps().iter().map(|p| (p.pid.to_string(), p.name().to_owned())).collect()
}

const SS: &str = "ss [-ltu]
Lists the network sockets of your programs, and those of everybody for root ('admin ss').
  -l only those that wait for a connection   -t only TCP   -u only UDP
  -a, -n and -p change nothing: all are listed, with numbers and with their program";

pub fn ss() {
    run("ss", SS, "ltuanp", |o, out| {
        let mut text = String::new();
        open("/proc/sockets")?.read_to_string(&mut text)?;
        ss_with(&o, &text, &names(), out)
    });
}

fn ss_with(o: &Options, text: &str, names: &HashMap<String, String>, out: Out) -> Ended {
    no_more(o, "ss")?;
    let mut rows = vec![row(["KIND", "STATE", "LOCAL", "REMOTE", "PID", "PROGRAM"])];
    for l in text.lines() {
        let [kind, state, local, remote, pid] = l.split(' ').collect::<Vec<_>>()[..] else { continue };
        let wanted = !o.has('t') && !o.has('u') || o.has(if kind == "tcp" { 't' } else { 'u' });
        if wanted && (!o.has('l') || state == "listen") {
            rows.push(row([kind, state, local, remote, pid, names.get(pid).map_or("?", String::as_str)]));
        }
    }
    table(&rows, out)?;
    Ok(0)
}

const LSOF: &str = "lsof [-p number] [file…]
Lists what your programs have open, and those of everybody for root ('admin lsof').
  -p only of the process with this number   With files: only who has them open
  Beside the numbers of what is open there are cwd, the folder of a program, and exe, its file.";

pub fn lsof() {
    run("lsof", LSOF, "p:", |o, out| {
        let names = names();
        let only = if o.has('p') { Some(o.number('p', 0u32)?.to_string()) } else { None };
        if let Some(p) = only.as_ref().filter(|p| !names.contains_key(*p)) {
            return say(format!("there is no process {p}"));
        }
        let mut all = Vec::new();
        for (pid, program) in &names {
            if only.as_ref().is_none_or(|p| p == pid) {
                all.extend(opened(pid, program));
            }
        }
        lsof_with(&o, all, out)
    });
}

/// Something that is open: number of the process, its program, its user, the descriptor and what it is.
type Opened = (u32, String, String, String, String);

/// Nothing of programs that belong to others: the system keeps that to itself.
fn opened(pid: &str, program: &str) -> Vec<Opened> {
    let folder = format!("/proc/{pid}");
    let Ok(s) = rt::fs::stat(&folder) else { return Vec::new() };
    let user = rt::user::name_of(s.uid).unwrap_or_else(|_| s.uid.to_string());
    let mut fds: Vec<String> = rt::fs::read_dir(&format!("{folder}/fd")).unwrap_or_default().iter().map(|e| e.name().to_owned()).collect();
    fds.sort_by_key(|n| n.parse::<u32>().unwrap_or(0));
    let own = ["cwd", "exe"].map(|n| (n.to_owned(), n.to_owned()));
    let all = own.into_iter().chain(fds.into_iter().map(|n| (format!("fd/{n}"), n)));
    all.filter_map(|(link, fd)| Some((pid.parse().ok()?, program.into(), user.clone(), fd, rt::fs::read_link(&format!("{folder}/{link}")).ok()?))).collect()
}

fn lsof_with(o: &Options, mut all: Vec<Opened>, out: Out) -> Ended {
    if !o.rest.is_empty() {
        let real = |f: &String| std::fs::canonicalize(f).map_or_else(|e| say(format!("{f}: {e}")), |p| Ok(p.to_string_lossy().into_owned()));
        let wanted = o.rest.iter().map(real).collect::<Result<Vec<_>, _>>()?;
        // A program can have opened it through a link.
        all.retain(|a| wanted.contains(&a.4) || std::fs::canonicalize(&a.4).is_ok_and(|p| wanted.iter().any(|w| p.as_os_str() == w.as_str())));
    }
    all.sort_by_key(|a| a.0);
    let mut rows = vec![row(["PID", "PROGRAM", "USER", "FD", "NAME"])];
    rows.extend(all.iter().map(|(pid, program, user, fd, what)| row([&pid.to_string(), program, user, fd, what])));
    table(&rows, out)?;
    Ok(i32::from(all.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::test::{file, tried};

    #[test]
    fn memory_has_units() {
        let free = |a: &[&str]| tried(a, "bmh", |o, out| free_with(&o, [8 << 20, 6 << 20, 2 << 20, 1 << 20], out));
        let words = |t: &str| t.lines().nth(1).unwrap().split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(words(&free(&[]).0), ["Memory:", "8192", "6144", "2048", "1024"]);
        assert_eq!(words(&free(&["-m"]).0), ["Memory:", "8", "6", "2", "1"]);
        assert_eq!(words(&free(&["-b"]).0)[1], "8388608");
        assert_eq!(words(&free(&["-h"]).0)[1], "8.0M");
        assert_eq!((free(&["x"]).1, free(&["-x"]).1), (2, 2));
    }

    #[test]
    fn mounts_are_read() {
        let all = mounts("initrd /sys initrd ro 0 0\nvda2\\040(HOME) /home ext4 rw 0 0\nbroken\n");
        assert_eq!(all.len(), 2);
        assert_eq!((all[1].source.as_str(), all[1].path.as_str(), all[1].rights.as_str()), ("vda2 (HOME)", "/home", "rw"));
    }

    #[test]
    fn sockets_are_chosen() {
        let text = "tcp listen *:80 - 7\ntcp connected 10.0.2.15:5000 1.2.3.4:443 8\nudp open *:53 - 9\nbroken\n";
        let names = [("7".to_owned(), "web".to_owned())].into();
        let ss = |a: &[&str]| tried(a, "ltuanp", |o, out| ss_with(&o, text, &names, out));
        assert_eq!(ss(&[]).0.lines().count(), 4);
        assert_eq!(ss(&["-l"]).0, "KIND  STATE   LOCAL  REMOTE  PID  PROGRAM\ntcp   listen  *:80   -       7    web\n");
        assert_eq!((ss(&["-tlnp"]).0.lines().count(), ss(&["-u"]).0.lines().count(), ss(&["-tu"]).0.lines().count()), (2, 2, 4));
        assert_eq!(ss(&["x"]).1, 2);
    }

    #[test]
    fn open_files_are_chosen() {
        let f = file("lsof", "");
        let real = std::fs::canonicalize(&f).unwrap().to_string_lossy().into_owned();
        let all = || vec![(12, "b".into(), "me".into(), "3".into(), real.clone()), (3, "a".into(), "me".into(), "0".into(), "terminal:".to_owned())];
        let lsof = |a: &[&str]| tried(a, "p:", |o, out| lsof_with(&o, all(), out));
        assert_eq!(lsof(&[]).0.lines().map(|l| l.split(' ').next().unwrap()).collect::<Vec<_>>(), ["PID", "3", "12"]);
        assert!(lsof(&[&f]).0.lines().nth(1).unwrap().starts_with("12 ") && lsof(&[&f]).0.lines().count() == 2);
        assert_eq!(lsof(&["/no/such"]).1, 1);
        std::fs::remove_file(f).unwrap();
    }
}
