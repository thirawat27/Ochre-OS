//! What takes time, in threads of its own, and the rules for what the user writes.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

use alovira::tr;
use rt::net::{Addr, TcpStream};

pub const DOWNLOADS: &str = "/home/Downloads";
pub const MOST_PORTS: usize = 64;
/// Between two pings.
const PING_MS: u64 = 1000;
/// For an answer: the first ping may have to wait a second until the network asks for the address of
/// a neighbour.
const ANSWER_MS: u64 = 4000;
/// At a time. The kernel waits up to ten seconds for a computer that does not answer.
const PORTS_AT_ONCE: usize = 4;
/// Of a download. The rest of the disk stays free for others.
const MOST_BYTES: u64 = 4 << 30;

/// Something that a thread does. It ends soon after this is gone.
pub struct Job<T> {
    news: Receiver<T>,
    stop: Arc<AtomicBool>,
}

impl<T: Send + 'static> Job<T> {
    pub fn start(work: impl FnOnce(&Out<T>) + Send + 'static) -> Self {
        let (to, news) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let out = Out { to, stop: stop.clone() };
        std::thread::spawn(move || {
            work(&out);
            drop(out);
            alovira::waker().wake();
        });
        Self { news, stop }
    }

    /// What came since the last time, and whether the work is over.
    pub fn take(&self) -> (Vec<T>, bool) {
        let mut all = Vec::new();
        loop {
            match self.news.try_recv() {
                Ok(n) => all.push(n),
                Err(e) => return (all, e == TryRecvError::Disconnected),
            }
        }
    }
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub struct Out<T> {
    to: Sender<T>,
    stop: Arc<AtomicBool>,
}

impl<T> Out<T> {
    pub fn say(&self, news: T) {
        if self.to.send(news).is_ok() {
            alovira::waker().wake();
        }
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// What went wrong, for people.
pub fn why(e: isize) -> String {
    match -e {
        abi::err::ENOENT => tr("There is no computer with this name.").into(),
        abi::err::ETIMEDOUT => tr("No answer came in time.").into(),
        abi::err::ECONNREFUSED => tr("The computer refused the connection.").into(),
        abi::err::EHOSTUNREACH => tr("The computer cannot be reached.").into(),
        abi::err::ENOTCONN => tr("There is no connection to a network.").into(),
        code => abi::err::name(-code).to_owned(),
    }
}

pub fn show(a: Addr) -> String {
    match a {
        Addr::V4(ip) => rt::net::fmt_ip(ip),
        Addr::V6(ip) => rt::net::fmt_ip6(ip),
    }
}

/// The name of a computer, also out of a whole address of a page.
pub fn host(text: &str) -> Option<String> {
    let t = text.trim();
    let t = t.split_once("://").map_or(t, |(_, rest)| rest);
    let t = t.split(['/', '?', '#']).next().unwrap_or("");
    let t = t.strip_prefix('[').and_then(|t| t.split_once(']')).map_or(t, |(ip, _)| ip);
    // One colon is before a port; an IPv6 address has more of them.
    let t = if t.matches(':').count() == 1 { t.split(':').next().unwrap_or("") } else { t };
    let good = |c: char| c.is_alphanumeric() || matches!(c, '-' | '.' | '_' | ':');
    (!t.is_empty() && t.len() <= 253 && t.chars().all(good)).then(|| t.to_lowercase())
}

/// "22, 80 8000-8003" as numbers in order.
pub fn ports(text: &str) -> Option<Vec<u16>> {
    let mut all = Vec::new();
    for part in text.split([',', ' ', ';']).filter(|p| !p.is_empty()) {
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        let (a, b): (u16, u16) = (a.parse().ok()?, b.parse().ok()?);
        if a == 0 || b < a || usize::from(b - a) >= MOST_PORTS {
            return None;
        }
        all.extend(a..=b);
    }
    all.sort_unstable();
    all.dedup();
    (!all.is_empty() && all.len() <= MOST_PORTS).then_some(all)
}

/// What usually answers at a port.
pub fn service(port: u16) -> &'static str {
    match port {
        21 => "FTP",
        22 => "SSH",
        23 => "Telnet",
        25 | 587 => "SMTP",
        53 => "DNS",
        80 | 8000 | 8080 => "HTTP",
        110 => "POP3",
        143 => "IMAP",
        443 | 8443 => "HTTPS",
        445 => "SMB",
        993 => "IMAPS",
        3306 => "MySQL",
        3389 => "RDP",
        5432 => "PostgreSQL",
        6379 => "Redis",
        _ => "",
    }
}

// ---- ping ----------------------------------------------------------------------------

pub enum Ping {
    To(String),
    /// Milliseconds.
    Answer(f32),
    Lost(String),
    Failed(String),
}

pub fn ping(host: String) -> Job<Ping> {
    Job::start(move |out| {
        let to = match rt::net::resolve_any(&host) {
            Ok(a) => a,
            Err(e) => return out.say(Ping::Failed(why(e))),
        };
        out.say(Ping::To(show(to)));
        let mut n: u16 = 0;
        while !out.stopped() {
            n = n.wrapping_add(1);
            let start = Instant::now();
            let answer = match to {
                Addr::V4(ip) => rt::net::ping(ip, n, ANSWER_MS),
                Addr::V6(ip) => rt::net::ping6(ip, n, ANSWER_MS),
            };
            out.say(match answer {
                Ok(us) => Ping::Answer(us as f32 / 1000.0),
                Err(e) => Ping::Lost(why(e)),
            });
            std::thread::sleep(Duration::from_millis(PING_MS).saturating_sub(start.elapsed()));
        }
    })
}

/// The numbers under the chart: sent, answered, and the least, mean and most time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Times {
    pub sent: u32,
    pub got: u32,
    pub least: f32,
    pub sum: f32,
    pub most: f32,
}

impl Times {
    pub fn add(&mut self, ms: Option<f32>) {
        self.sent += 1;
        let Some(ms) = ms else { return };
        self.least = if self.got == 0 { ms } else { self.least.min(ms) };
        self.most = self.most.max(ms);
        self.got += 1;
        self.sum += ms;
    }

    pub fn lost(&self) -> f32 {
        (self.sent - self.got) as f32 * 100.0 / self.sent.max(1) as f32
    }

    pub fn mean(&self) -> f32 {
        self.sum / self.got.max(1) as f32
    }
}

// ---- names ---------------------------------------------------------------------------

/// The address of a name, and how long it took in milliseconds.
pub fn lookup(host: String) -> Job<Result<(String, u64), String>> {
    Job::start(move |out| {
        let start = Instant::now();
        let r = rt::net::resolve_any(&host);
        out.say(r.map(|a| (show(a), start.elapsed().as_millis() as u64)).map_err(why));
    })
}

// ---- ports ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Port {
    Waits,
    Open(u64),
    Closed,
    Silent,
}

pub enum Ports {
    To(String),
    One(usize, Port),
    Failed(String),
}

pub fn check(host: String, ports: Vec<u16>) -> Job<Ports> {
    Job::start(move |out| {
        let to = match rt::net::resolve_any(&host) {
            Ok(a) => a,
            Err(e) => return out.say(Ports::Failed(why(e))),
        };
        out.say(Ports::To(show(to)));
        let next = std::sync::Mutex::new(ports.iter().copied().enumerate());
        std::thread::scope(|s| {
            for _ in 0..PORTS_AT_ONCE.min(ports.len()) {
                let (next, out) = (&next, Out { to: out.to.clone(), stop: out.stop.clone() });
                s.spawn(move || {
                    while !out.stopped() {
                        let Some((i, port)) = next.lock().unwrap_or_else(|e| e.into_inner()).next() else { return };
                        let start = Instant::now();
                        out.say(match TcpStream::connect_addr(to, port) {
                            Ok(_) => Ports::One(i, Port::Open(start.elapsed().as_millis() as u64)),
                            Err(e) if e == -abi::err::ECONNREFUSED => Ports::One(i, Port::Closed),
                            Err(e) if e == -abi::err::ETIMEDOUT => Ports::One(i, Port::Silent),
                            Err(e) => return out.say(Ports::Failed(why(e))),
                        });
                    }
                });
            }
        });
    })
}

// ---- downloads -----------------------------------------------------------------------

pub enum Load {
    /// Bytes so far, and all where the server tells it.
    Part(u64, Option<u64>),
    Done(String, u64),
    Failed(String),
}

/// The name for a file from an address. It never leads out of the folder.
pub fn file_name(url: &str) -> String {
    let path = url.split_once("://").map_or(url, |(_, rest)| rest).split(['?', '#']).next().unwrap_or("");
    let last = path.split_once('/').map_or("", |(_, p)| p).rsplit('/').next().unwrap_or("");
    let good = |c: char| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ' | '+') { c } else { '_' };
    let name: String = last.replace("%20", " ").chars().map(good).take(60).collect();
    let name = name.trim_matches(['.', ' ']);
    if name.is_empty() { "download".into() } else { name.into() }
}

/// "a.txt", "a (2).txt", and so on: the first one that is free.
pub fn free_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let (stem, end) = name.rfind('.').filter(|i| *i > 0).map_or((name, ""), |i| name.split_at(i));
    std::iter::once(name.to_owned()).chain((2..).map(|n| format!("{stem} ({n}){end}"))).find(|n| !taken(n)).unwrap_or_default()
}

pub fn download(url: String) -> Job<Load> {
    Job::start(move |out| {
        out.say(match load(&url, out) {
            Ok((path, bytes)) => {
                rt::println!("network: saved {bytes} bytes to {path}");
                Load::Done(path, bytes)
            }
            Err(e) => {
                rt::println!("network: download failed: {e}");
                Load::Failed(e)
            }
        });
    })
}

fn load(url: &str, out: &Out<Load>) -> Result<(String, u64), String> {
    use std::io::Write;
    let disk = |e: std::io::Error| format!("{}: {e}", tr("Cannot save"));
    std::fs::create_dir_all(DOWNLOADS).map_err(disk)?;
    let there = |n: &str| Path::new(DOWNLOADS).join(n).exists();
    let name = free_name(&file_name(url), |n| there(n) || there(&format!("{n}.part")));
    let (path, part) = (format!("{DOWNLOADS}/{name}"), format!("{DOWNLOADS}/{name}.part"));
    let mut file = std::fs::File::create_new(&part).map_err(disk)?;
    let (mut bytes, mut told, mut wrong) = (0_u64, Instant::now(), None);
    let end = rt::http::download(url, MOST_BYTES, &mut |data, size| {
        if let Err(e) = file.write_all(data) {
            wrong = Some(disk(e));
            return false;
        }
        bytes += data.len() as u64;
        // Not for every packet.
        if told.elapsed() > Duration::from_millis(100) {
            told = Instant::now();
            out.say(Load::Part(bytes, size));
        }
        !out.stopped()
    });
    let end = match end {
        _ if wrong.is_some() => Err(wrong.unwrap_or_default()),
        _ if out.stopped() => Err(tr("Stopped").into()),
        Ok(200) => file.flush().map_err(disk),
        Ok(status) => Err(format!("{} {status}", tr("The server answered with"))),
        Err(rt::http::Error::Net(e)) => Err(why(e)),
        Err(rt::http::Error::BadUrl) => Err(tr("This is not an address of a file.").into()),
        Err(e) => Err(e.to_string()),
    };
    drop(file);
    let end = end.and_then(|()| std::fs::rename(&part, &path).map_err(disk));
    if end.is_err() {
        // Half a file is of no use.
        _ = std::fs::remove_file(&part);
    }
    end.map(|()| (path, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_comes_out_of_what_people_paste() {
        let h = |t: &str| host(t);
        assert_eq!(h(" Example.org ").as_deref(), Some("example.org"));
        assert_eq!(h("https://example.org:8080/a?b").as_deref(), Some("example.org"));
        assert_eq!(h("http://[fe80::1]:80/").as_deref(), Some("fe80::1"));
        assert_eq!(h("2001:db8::7").as_deref(), Some("2001:db8::7"));
        for bad in ["", "  ", "a b", "x;y", "http://", &"a".repeat(254)] {
            assert_eq!(h(bad), None, "{bad}");
        }
    }

    #[test]
    fn ports_are_numbers_and_ranges() {
        assert_eq!(ports("443, 80 8000-8002;80"), Some(vec![80, 443, 8000, 8001, 8002]));
        assert_eq!(ports("65535"), Some(vec![65535]));
        for bad in ["", ",", "0", "65536", "9-5", "1-65535", "a", "1-", "1-40,100-140"] {
            assert_eq!(ports(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_file_stays_in_its_folder() {
        for (url, name) in [
            ("http://a.b/c/d.zip?x=/../y", "d.zip"),
            ("http://a.b", "download"),
            ("http://a.b/", "download"),
            ("http://a.b/..", "download"),
            ("http://a.b/a%2F..%2Fb", "a_2F.._2Fb"),
            ("http://a.b/my%20file.txt#z", "my file.txt"),
            ("http://a.b/.hidden", "hidden"),
        ] {
            assert_eq!(file_name(url), name, "{url}");
        }
        assert!(file_name(&format!("http://a.b/{}", "ก".repeat(500))).len() <= 180);
    }

    #[test]
    fn a_new_file_does_not_take_the_place_of_another() {
        let taken = ["a.txt", "a (2).txt", "b"];
        let free = |n: &str| free_name(n, |n| taken.contains(&n));
        assert_eq!([free("a.txt"), free("b"), free("c.d")], ["a (3).txt", "b (2)", "c.d"]);
    }

    #[test]
    fn lost_answers_do_not_change_the_times() {
        let mut t = Times::default();
        assert_eq!((t.lost(), t.mean()), (0.0, 0.0));
        [Some(4.0), None, Some(2.0), None].into_iter().for_each(|v| t.add(v));
        assert_eq!((t.sent, t.got, t.least, t.mean(), t.most, t.lost()), (4, 2, 2.0, 3.0, 4.0, 50.0));
    }
}
