//! `/proc`: what the kernel knows, as text files in the usual
//! form, so that scripts and ported programs find it.
//!
//! A file's text is made anew at every read. `/proc/PID` has `cmdline`,
//! `comm`, `status`, and for its owner and root also `environ`, `maps`,
//! `cwd`, `exe` and `fd`; `/proc/self` is the reader. A program in a sandbox
//! sees only the processes it may know of. `sockets` has only the reader's own
//! network sockets, and all of them for root.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::fmt::Write;
use core::sync::atomic::Ordering::Relaxed;

use super::{FileSystem, FsResult, Inode, dirent};
use crate::mm::paging::flags;
use crate::mm::vmm::VmaKind;
use crate::proc::{self, FdObj, Process};
use abi::{DirEntry, Stat, err};

const FILES: [&str; 10] = ["cmdline", "cpuinfo", "filesystems", "loadavg", "meminfo", "mounts", "sockets", "stat", "uptime", "version"];
const OF_PROCESS: [&str; 5] = ["cmdline", "comm", "environ", "maps", "status"];
const LINKS: [&str; 2] = ["cwd", "exe"];

enum Node {
    Root,
    File(&'static str),
    Link(String),
    Process(Arc<Process>),
    ProcessFile(Arc<Process>, &'static str),
    /// `/proc/PID/fd`.
    Open(Arc<Process>),
}

pub struct ProcFs;

impl FileSystem for ProcFs {
    fn root(&self) -> Arc<dyn Inode> {
        Arc::new(Node::Root)
    }
    fn name(&self) -> &'static str {
        "proc"
    }
}

/// The processes that the reader may know of.
fn seen() -> impl Iterator<Item = Arc<Process>> {
    proc::all().into_iter().filter(|p| crate::sandbox::sees(p))
}

fn find(name: &str) -> FsResult<Arc<Process>> {
    let pid = name.parse().map_err(|_| -err::ENOENT)?;
    proc::get(pid).filter(|p| crate::sandbox::sees(p) && p.pid.to_string() == name).ok_or(-err::ENOENT)
}

impl Inode for Node {
    fn stat(&self) -> Stat {
        let st = |mode: u16, size: u64| Stat { mode, size, read_only: 1, ..Default::default() };
        let of = |p: &Process, st: Stat| Stat { uid: p.cred().uid, gid: p.cred().gid, ..st };
        match self {
            Node::Root => Stat { is_dir: 1, ..st(0o555, 0) },
            Node::File(_) => st(0o444, self.text().len() as u64),
            Node::Link(to) => Stat { is_link: 1, ..st(0o777, to.len() as u64) },
            Node::Process(p) => of(p, Stat { is_dir: 1, ..st(0o555, 0) }),
            Node::Open(p) => of(p, Stat { is_dir: 1, ..st(0o500, 0) }),
            Node::ProcessFile(p, name) => of(p, st(if matches!(*name, "environ" | "maps") { 0o400 } else { 0o444 }, self.text().len() as u64)),
        }
    }

    fn read_at(&self, off: u64, buf: &mut [u8]) -> FsResult<usize> {
        if self.stat().is_dir != 0 {
            return Err(-err::EISDIR);
        }
        let text = self.text();
        let rest = text.as_bytes().get(off as usize..).unwrap_or_default();
        let n = rest.len().min(buf.len());
        buf[..n].copy_from_slice(&rest[..n]);
        Ok(n)
    }

    fn lookup(&self, name: &str) -> FsResult<Arc<dyn Inode>> {
        let node = match self {
            Node::Root if name == "self" => Node::Link(proc::current_pid().to_string()),
            Node::Root => match FILES.iter().find(|f| **f == name) {
                Some(f) => Node::File(f),
                None => Node::Process(find(name)?),
            },
            Node::Process(p) if name == "fd" => Node::Open(p.clone()),
            Node::Process(p) if LINKS.contains(&name) => {
                let me = crate::users::current();
                if !me.is_root() && me.uid != p.cred().uid {
                    return Err(-err::EACCES);
                }
                Node::Link(if name == "cwd" { p.cwd.lock().clone() } else { p.path.clone() })
            }
            Node::Process(p) => Node::ProcessFile(p.clone(), OF_PROCESS.iter().find(|f| **f == name).ok_or(-err::ENOENT)?),
            Node::Open(p) => {
                let fd = name.parse().map_err(|_| -err::ENOENT)?;
                Node::Link(kind(&p.get_fd(fd).map_err(|_| -err::ENOENT)?).into())
            }
            _ => return Err(-err::ENOTDIR),
        };
        Ok(Arc::new(node))
    }

    fn readdir(&self) -> FsResult<Vec<DirEntry>> {
        let file = |n: &&str| dirent(n, 0, false, 0);
        Ok(match self {
            Node::Root => {
                let own = Some(dirent("self", 0, false, 0));
                seen().map(|p| dirent(&p.pid.to_string(), 0, true, 0)).chain(own).chain(FILES.iter().map(file)).collect()
            }
            Node::Process(_) => OF_PROCESS.iter().chain(&LINKS).map(file).chain([dirent("fd", 0, true, 0)]).collect(),
            Node::Open(p) => {
                let open: Vec<bool> = p.fds.lock().iter().map(Option::is_some).collect();
                (0..open.len()).filter(|&i| open[i]).map(|i| dirent(&i.to_string(), 0, false, 0)).collect()
            }
            _ => return Err(-err::ENOTDIR),
        })
    }

    fn readlink(&self) -> FsResult<String> {
        if let Node::Link(to) = self { Ok(to.clone()) } else { Err(-err::EINVAL) }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// What a descriptor is, as the target of its link.
fn kind(o: &FdObj) -> &str {
    match o {
        FdObj::File(f) if !f.path.is_empty() => &f.path,
        FdObj::File(_) => "file:",
        FdObj::Socket(_) => "socket:",
        FdObj::Audio(_) => "audio:",
        FdObj::Pipe(_) => "pipe:",
        FdObj::Shm(_) => "memory:",
        FdObj::Local(_) | FdObj::Listener(_) => "local:",
        FdObj::Pty(_) => "terminal:",
        FdObj::Gpu(_) => "graphics:",
    }
}

impl Node {
    fn text(&self) -> String {
        match self {
            Node::File(name) => system(name),
            Node::ProcessFile(p, name) => process(p, name),
            _ => String::new(),
        }
    }
}

fn process(p: &Process, name: &str) -> String {
    let nul_ended = |parts: &mut dyn Iterator<Item = &str>| parts.fold(String::new(), |s, a| s + a + "\0");
    match name {
        "comm" => format!("{}\n", p.name),
        "cmdline" => nul_ended(&mut core::iter::once(p.path.as_str()).chain(p.args.iter().map(String::as_str))),
        "environ" => p.env.clone().unwrap_or_default(),
        "maps" => {
            let areas: Vec<_> = p.aspace.lock().vmas.values().map(|v| (v.start, v.end, v.flags, v.kind)).collect();
            areas.iter().fold(String::new(), |mut s, &(start, end, fl, kind)| {
                let (w, x) = (if fl & flags::WRITE != 0 { 'w' } else { '-' }, if fl & flags::EXEC != 0 { 'x' } else { '-' });
                let _ = writeln!(s, "{start:x}-{end:x} r{w}{x}{} 0 00:00 0", if kind == VmaKind::Anon { 'p' } else { 's' });
                s
            })
        }
        _ => {
            let infos = proc::infos();
            let Some(i) = infos.iter().find(|i| i.pid == p.pid) else { return String::new() };
            let state = ["R (running)", "R (running)", "S (sleeping)", "Z (zombie)"][i.state.min(3) as usize];
            let c = p.cred();
            let (uid, gid) = (c.uid, c.gid);
            let boxed = p.sandbox.lock().is_some() as u32;
            format!(
                "Name:\t{}\nState:\t{state}\nPid:\t{}\nPPid:\t{}\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\nGid:\t{gid}\t{gid}\t{gid}\t{gid}\nVmRSS:\t{} kB\nThreads:\t{}\nSandbox:\t{boxed}\nCpuTimeMs:\t{}\n",
                i.name(),
                i.pid,
                i.ppid,
                i.mem_kb,
                i.threads,
                i.cpu_ms
            )
        }
    }
}

fn system(name: &str) -> String {
    let mut s = String::new();
    let _ = match name {
        "version" => writeln!(s, "{} ({})", abi::VERSION, crate::arch::NAME),
        "cmdline" => writeln!(s, "{}", crate::cmdline()),
        "uptime" => {
            let up = crate::hal::now_ms();
            let idle: u64 = proc::cpu_times().iter().map(|c| c.idle_ms).sum();
            writeln!(s, "{}.{:02} {}.{:02}", up / 1000, up % 1000 / 10, idle / 1000, idle % 1000 / 10)
        }
        "meminfo" => {
            let (total, free) = crate::mm::frame::stats();
            let heap = crate::mm::heap::used_bytes();
            writeln!(s, "MemTotal: {:>12} kB\nMemFree: {:>13} kB\nMemAvailable: {:>8} kB\nSlab: {:>16} kB", total / 1024, free / 1024, free / 1024, heap / 1024)
        }
        // Not an average over time, which the kernel does not keep: what is ready to run now.
        "loadavg" => {
            let running: u32 = proc::cpu_times().iter().map(|c| c.runnable).sum();
            writeln!(s, "{running}.00 {running}.00 {running}.00 {running}/{} {}", proc::all().len(), proc::current_pid())
        }
        "stat" => {
            let times = proc::cpu_times();
            let line = |busy: u64, idle: u64| format!("{} 0 0 {} 0 0 0 0 0 0", busy / 10, idle / 10);
            let _ = writeln!(s, "cpu  {}", line(times.iter().map(|c| c.busy_ms).sum(), times.iter().map(|c| c.idle_ms).sum()));
            for (i, c) in times.iter().enumerate() {
                let _ = writeln!(s, "cpu{i} {}", line(c.busy_ms, c.idle_ms));
            }
            let of_all = |count: fn(&crate::percpu::PerCpu) -> u64| (0..crate::percpu::count()).map(|i| count(crate::percpu::get(i))).sum::<u64>();
            let _ = writeln!(s, "intr {}\nctxt {}", of_all(|c| c.interrupts.load(Relaxed)), of_all(|c| c.switches.load(Relaxed)));
            writeln!(s, "btime {}\nprocesses {}", crate::time::unix_time().saturating_sub(crate::hal::now_ms() / 1000), proc::all().len())
        }
        "cpuinfo" => {
            for (i, model) in (0..crate::percpu::count()).filter(|&i| crate::percpu::get(i).online.load(Relaxed)).map(|i| (i, crate::arch::cpu_name())) {
                let _ = writeln!(s, "processor\t: {i}\nmodel name\t: {model}\n");
            }
            Ok(())
        }
        "sockets" => {
            let me = crate::users::current();
            for (pid, line) in crate::net::sockets() {
                if proc::get(pid).is_some_and(|p| crate::sandbox::sees(&p) && (me.is_root() || me.uid == p.cred().uid)) {
                    let _ = writeln!(s, "{line} {pid}");
                }
            }
            Ok(())
        }
        "filesystems" => writeln!(s, "\text4\n\tvfat\nnodev\tproc\nnodev\tdevfs\nnodev\tramfs\nnodev\tinitrd"),
        _ => {
            for (path, source, kind) in super::mounts() {
                let _ = writeln!(s, "{} {path} {kind} {} 0 0", source.replace(' ', "\\040"), if matches!(kind, "initrd" | "proc") { "ro" } else { "rw" });
            }
            Ok(())
        }
    };
    s
}
