//! `top` and `watch`: they stay on the screen and look again and again.

use crate::files::human;
use crate::less::{KEYS, clean, print};
use crate::system::begin;
use crate::tool::{Ended, Options, Stop, misuse, run, say, width_of};
use rt::pty;
use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The screen for a program alone, and keys at once. Afterwards all is as before.
struct Screen(usize);

impl Screen {
    fn new() -> Option<Self> {
        let old = pty::mode(KEYS).ok().filter(|_| pty::is_terminal(1))?;
        pty::set_mode(KEYS, old & !(pty::ICANON | pty::ECHO | pty::ISIG)).ok()?;
        print(b"\x1b[?1049h\x1b[?25l");
        Some(Self(old))
    }

    /// Shows lines, cut to the size of the window.
    fn show(&self, lines: &[String], titles: usize) {
        let (rows, columns) = pty::size(1).unwrap_or((24, 80));
        print(page(lines, titles, usize::from(columns).max(1), usize::from(rows).max(1)).as_bytes());
    }

    /// Waits for a key. `None` if none came in time.
    fn key(&self, wait: Duration) -> Option<Key> {
        let until = Instant::now() + wait;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let mut look = [abi::PollFd { fd: KEYS as i32, events: abi::poll::IN, revents: 0 }];
            // A signal ends the waiting early.
            let _ = rt::fs::poll(&mut look, Some(left.as_millis() as u64));
            if look[0].revents != 0 {
                let mut buf = [0; 64];
                return match rt::fs::read_fd(KEYS, &mut buf) {
                    Ok(n) if n > 0 => Some(if buf[..n].iter().any(|b| matches!(b, b'q' | b'Q' | 3)) { Key::End } else { Key::Sign(buf[0]) }),
                    Err(e) if e == -abi::err::EINTR => continue,
                    // Without a terminal nobody could ever end it.
                    _ => Some(Key::End),
                };
            }
            if left.is_zero() {
                return None;
            }
        }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        print(b"\x1b[?25h\x1b[?1049l");
        let _ = pty::set_mode(KEYS, self.0);
    }
}

enum Key {
    /// q or Ctrl+C
    End,
    Sign(u8),
}

/// Titles stand out. Nothing is cleared before it is written over, so nothing flickers.
fn page(lines: &[String], titles: usize, w: usize, h: usize) -> String {
    let mut all = String::from("\x1b[H");
    for (i, l) in lines.iter().take(h).enumerate() {
        let mut n = 0;
        let end = l.char_indices().find(|(_, c)| (n += width_of(*c), n > w).1).map_or(l.len(), |c| c.0);
        let cut = &l[..end];
        if i > 0 {
            all.push_str("\r\n");
        }
        all.push_str(&if i < titles { format!("\x1b[1m{cut}\x1b[0m\x1b[K") } else { format!("{cut}\x1b[K") });
    }
    all + "\x1b[J"
}

const TOP: &str = "top [-b] [-n times] [-d seconds] [-o order]
Shows the programs, first those that work the most.
  Keys: c by CPU, m by memory, p by number, Space looks again, q ends it
  -o cpu, mem, pid or name: the order   -d time between two looks (2 seconds)   -n ends after so many
  -b writes lists, for a pipe or a file (one, if -n does not say more)";

pub fn top() {
    run("top", TOP, "bn:d:o:", |o, out| {
        let wait = seconds(&o, 'd', 2.0)?;
        let mut order = match o.value('o').unwrap_or("cpu") {
            "cpu" => b'c',
            "mem" => b'm',
            "pid" => b'p',
            "name" => b'n',
            x => return misuse(format!("-o: '{x}' is not known (cpu, mem, pid or name)")),
        };
        let screen = if o.has('b') { None } else { Screen::new() };
        let times = o.number('n', if screen.is_some() { u64::MAX } else { 1 })?;
        let mut before = snapshot();
        // A first short look, to know who works right now.
        std::thread::sleep(Duration::from_millis(300));
        for i in 0..times {
            let now = snapshot();
            let system = rt::sysinfo();
            let Some(s) = &screen else {
                if i > 0 {
                    writeln!(out)?;
                }
                list(&system, &before, &now, order).iter().try_for_each(|l| writeln!(out, "{l}"))?;
                out.flush()?;
                before = now;
                if i + 1 < times {
                    std::thread::sleep(wait);
                }
                continue;
            };
            let next = Instant::now() + wait;
            loop {
                s.show(&list(&system, &before, &now, order), 2);
                match s.key(next.saturating_duration_since(Instant::now())) {
                    Some(Key::End) => return Ok(0),
                    // Another order shows the same numbers.
                    Some(Key::Sign(k @ (b'c' | b'm' | b'p' | b'n'))) => order = k,
                    Some(Key::Sign(b' ')) | None => break,
                    Some(_) => {}
                }
            }
            before = now;
        }
        Ok(0)
    });
}

fn seconds(o: &Options, c: char, usual: f64) -> Result<Duration, Stop> {
    let s = o.number(c, usual)?;
    if (0.1..=86400.0).contains(&s) { Ok(Duration::from_secs_f64(s)) } else { misuse(format!("-{c}: a time from 0.1 to 86400 seconds, please")) }
}

type Look = (Instant, Vec<abi::ProcInfo>);

fn snapshot() -> Look {
    (Instant::now(), rt::proc::ps())
}

fn list(i: &abi::SysInfo, before: &Look, now: &Look, order: u8) -> Vec<String> {
    let old: HashMap<u32, u64> = before.1.iter().map(|p| (p.pid, p.cpu_ms)).collect();
    let passed = (now.0 - before.0).as_millis().max(1) as f64;
    // One that is new worked all its time since then.
    let mut all: Vec<(f64, &abi::ProcInfo)> =
        now.1.iter().map(|p| (p.cpu_ms.saturating_sub(*old.get(&p.pid).unwrap_or(&0)) as f64 * 100.0 / passed, p)).collect();
    all.sort_by(|(x, a), (y, b)| {
        let (cpu, mem) = (y.total_cmp(x), b.mem_kb.cmp(&a.mem_kb));
        let first = match order {
            b'm' => mem.then(cpu),
            b'n' => a.name().cmp(b.name()),
            b'p' => std::cmp::Ordering::Equal,
            _ => cpu.then(mem),
        };
        first.then(a.pid.cmp(&b.pid))
    });
    let up = i.uptime_ms / 1000;
    let busy = all.iter().map(|p| p.0).sum::<f64>() / f64::from(i.ncpu.max(1));
    let used = i.total_mem.saturating_sub(i.free_mem);
    let mut lines = vec![
        format!(
            "Up {}:{:02}:{:02}   Programs: {}   CPU: {:.0}% of {}   Memory: {} of {}",
            up / 3600,
            up / 60 % 60,
            up % 60,
            all.len(),
            busy.min(100.0),
            i.ncpu,
            human(used),
            human(i.total_mem)
        ),
        format!("{:>6}  {:<8} {:>4} {:>6} {:>8} {:>10}  NAME", "PID", "STATE", "THR", "CPU%", "MEM", "TIME"),
    ];
    lines.extend(all.iter().map(|(cpu, p)| {
        let state = ["running", "ready", "waiting", "ended"].get(p.state as usize).unwrap_or(&"?");
        let time = format!("{}:{:02}.{:02}", p.cpu_ms / 60_000, p.cpu_ms / 1000 % 60, p.cpu_ms / 10 % 100);
        format!("{:>6}  {state:<8} {:>4} {cpu:>6.1} {:>8} {time:>10}  {}", p.pid, p.threads, human(p.mem_kb * 1024), clean(p.name()))
    }));
    lines
}

const WATCH: &str = "watch [-n seconds] [-tg] program [argument…]
Starts a program again and again and shows what it writes. q ends it.
  -n time between two starts (2 seconds)   -t without the title   -g ends when something changes
Example: watch -n 1 ls";

pub fn watch() {
    run("watch", WATCH, "+n:tg", |o, _| watch_with(&o));
}

fn watch_with(o: &Options) -> Ended {
    let wait = seconds(o, 'n', 2.0)?;
    if o.rest.is_empty() {
        return misuse("which program? Try watch --help");
    }
    let Some(screen) = Screen::new() else { return say("this needs a terminal") };
    let titles = if o.has('t') { 0 } else { 1 };
    let title = [format!("Every {} s: {}   (q ends)", wait.as_secs_f64(), clean(&o.rest.join(" "))), String::new()];
    let mut last: Option<Vec<String>> = None;
    loop {
        let args = o.rest.clone();
        // The program can take long; q has to work meanwhile.
        let work = std::thread::Builder::new().spawn(move || output(&args))?;
        while !work.is_finished() {
            if matches!(screen.key(Duration::from_millis(50)), Some(Key::End)) {
                return Ok(0);
            }
        }
        let new = work.join().map_err(|_| Stop::Say("the program could not be started".into(), 1))?.map_err(|(t, c)| Stop::Say(t, c))?;
        let lines: Vec<String> = title[..2 * titles].iter().chain(&new).cloned().collect();
        screen.show(&lines, titles);
        if o.has('g') && last.as_ref().is_some_and(|l| *l != new) || matches!(screen.key(wait), Some(Key::End)) {
            return Ok(0);
        }
        last = Some(new);
    }
}

/// What a program writes, mistakes after the rest.
fn output(args: &[String]) -> Result<Vec<String>, (String, i32)> {
    let r = begin(args, |c: &mut Command| c.stdin(Stdio::null()).output())?;
    if r.status.code() == Some(127) {
        return Err((format!("{}: command not found", args[0]), 127));
    }
    Ok([r.stdout, r.stderr].iter().flat_map(|t| String::from_utf8_lossy(t).lines().map(clean).collect::<Vec<_>>()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_fits() {
        let l = ["title".to_owned(), "ที่นี่กี่ปี".into(), "c".into()];
        assert_eq!(page(&l, 1, 3, 2), "\x1b[H\x1b[1mtit\x1b[0m\x1b[K\r\nที่นี่กี่\x1b[K\x1b[J");
        assert_eq!(page(&l[2..], 0, 3, 2), "\x1b[Hc\x1b[K\x1b[J");
        assert_eq!(page(&[], 1, 3, 2), "\x1b[H\x1b[J");
    }

    #[test]
    fn programs_are_sorted() {
        let p = |pid, cpu_ms, mem_kb, name: &[u8]| {
            let mut n = [0; 32];
            n[..name.len()].copy_from_slice(name);
            abi::ProcInfo { pid, cpu_ms, mem_kb, name: n, threads: 1, ..Default::default() }
        };
        let start = Instant::now();
        let before = (start, vec![p(1, 1000, 9000, b"idle"), p(2, 500, 2048, b"busy")]);
        let now = (start + Duration::from_secs(1), vec![p(1, 1000, 9000, b"idle"), p(2, 1000, 2048, b"busy"), p(3, 100, 10, b"new")]);
        let i = abi::SysInfo { total_mem: 1 << 30, free_mem: 1 << 29, uptime_ms: 3_723_000, ncpu: 2, ..Default::default() };
        let l = list(&i, &before, &now, b'c');
        assert_eq!(l[0], "Up 1:02:03   Programs: 3   CPU: 30% of 2   Memory: 512.0M of 1.0G");
        assert_eq!(l[1], "   PID  STATE     THR   CPU%      MEM       TIME  NAME");
        assert_eq!(l[2], "     2  running     1   50.0     2.0M    0:01.00  busy");
        let names = |o| list(&i, &before, &now, o)[2..].iter().map(|l| l.rsplit(' ').next().unwrap().to_owned()).collect::<Vec<_>>().join(" ");
        assert_eq!([names(b'c'), names(b'm'), names(b'p'), names(b'n')], ["busy new idle", "idle busy new", "idle busy new", "busy idle new"]);
    }

    #[test]
    fn times_have_limits() {
        let of = |a: &str| seconds(&Options::read([a.to_owned()], "n:").unwrap(), 'n', 2.0);
        assert_eq!(of("-n0.5").unwrap(), Duration::from_millis(500));
        assert!(of("-n0").is_err() && of("-nnan").is_err() && of("-n1e9").is_err());
    }

    #[test]
    fn missing_programs_are_told() {
        assert_eq!(output(&["no-such-program".into()]).unwrap_err().1, 127);
    }
}
