//! The part of the service that talks to the network. It runs as the user in a sandbox and has one
//! thread for each connection, with a limit on how many. Descriptor 0 is the channel to the monitor,
//! 1 the listener for programs on this machine.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use abi::{err, user};
use peers::announce::{self, Announcement};
use peers::around::Around;
use peers::book::{self, Paired};
use peers::limit::Limit;
use peers::wire::{Message, Why};
use peers::{Key, PORT, PROTOCOL, hex, pair, unhex};
use rt::fs::{self, File};
use rt::net::{Addr, TcpListener, TcpStream};
use rt::{local, proc};
use tls::pinned::Pinned;

use crate::ask::{ANSWER_SECS, Question, RECEIVED, What, host_port};
use crate::files::{self, Coming, Offer};
use crate::meet::{STEP, nonce};
use crate::monitor::{may_ask, read_line};
use crate::talk::{Done, Fail, Wire};

/// Connections from others at once, and from one address.
const MOST_IN: usize = 16;
const MOST_FROM_ONE: usize = 4;
/// Of programs on this machine.
const MOST_OUT: usize = 16;
/// The handshake has so long.
const HANDSHAKE: Duration = Duration::from_secs(10);
const ANNOUNCE: Duration = Duration::from_secs(60);
const EVERYBODY: [IpAddr; 2] = [IpAddr::V4(Ipv4Addr::BROADCAST), IpAddr::V6(Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 1))];
const MINUTE: u64 = 60_000;
/// Files and folders of one shared folder that are told.
const MOST_ITEMS: usize = 10_000;

struct Inner {
    name: String,
    paired: Vec<Paired>,
    around: Around,
    /// Connections from others, by address.
    from: Vec<IpAddr>,
    /// Questions that are open, with the machine that they are about and the answer.
    questions: Vec<(u32, Key, Option<bool>)>,
    /// Who waits for the process that runs a command.
    sessions: HashMap<u32, Sender<File>>,
    out: usize,
    /// How often strangers may ask to pair, all together: a stranger can have any number of keys.
    pairing: Limit,
    /// For each paired machine: what it wants to send, and wrong passwords.
    sending: HashMap<Key, Limit>,
    wrong: HashMap<Key, Limit>,
    answers: Limit,
}

struct Net {
    inner: Mutex<Inner>,
    pinned: Pinned,
    share: Option<String>,
    channel: File,
    /// `None` if another program has the port: then others are found by address only.
    udp: Option<UdpSocket>,
    next: AtomicU32,
    began: Instant,
}

pub fn run() -> Result<(), String> {
    if rt::user::uid() == user::ROOT || local::peer(0).is_err() {
        return Err("the service starts this".into());
    }
    // Handed over by the monitor, and owned from here on.
    let (channel, door) = (File::from_fd(0), 1);
    let mut lines = Lines { from: &channel, rest: Vec::new() };
    let (mut secret, mut share, mut name, mut paired) = (None, None, String::new(), Vec::new());
    loop {
        let line = lines.next().ok_or("the monitor has gone")?;
        match line.split_once(' ').unwrap_or((&line, "")) {
            ("key", k) => secret = unhex(k),
            ("share", s) => share = Some(s.to_owned()),
            ("name", n) => name = n.to_owned(),
            ("pair", p) => paired.extend(book::read(p)),
            ("go", _) => break,
            _ => {}
        }
    }
    let rest = lines.rest;
    let pinned = Pinned::new(rt::random_fill, &secret.ok_or("there is no key")?, PROTOCOL).map_err(|_| "TLS does not begin")?;
    let listener = TcpListener::listen(PORT, MOST_IN).map_err(|e| format!("port {PORT}: {}", crate::why(e)))?;
    let udp = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, PORT)).ok();
    let mut rules = format!("w {RECEIVED}\n");
    if let Some(s) = &share {
        rules += &format!("r {s}\n");
    }
    proc::sandbox(&rules, abi::sandbox::NETWORK).map_err(crate::why)?;
    files::tidy(RECEIVED);
    let inner = Inner {
        name,
        paired,
        around: Around::default(),
        from: Vec::new(),
        questions: Vec::new(),
        sessions: HashMap::new(),
        out: 0,
        pairing: Limit::new(3, 10 * MINUTE),
        sending: HashMap::new(),
        wrong: HashMap::new(),
        answers: Limit::new(5, 10_000),
    };
    let net = Arc::new(Net { inner: Mutex::new(inner), pinned, share, channel, udp, next: AtomicU32::new(1), began: Instant::now() });
    rt::log("peer: ready");
    if net.udp.is_some() {
        let n = net.clone();
        thread::spawn(move || n.hear_others());
    }
    let n = net.clone();
    thread::spawn(move || n.accept(&listener));
    let n = net.clone();
    thread::spawn(move || n.serve(door));
    let mut lines = Lines { from: &net.channel, rest };
    let mut coming = Vec::new();
    while let Some(line) = lines.next() {
        match line.split_once(' ').unwrap_or((&line, "")) {
            ("name", n) => {
                net.lock().name = n.to_owned();
                net.announce(false);
            }
            ("paired", _) => coming.clear(),
            ("pair", p) => coming.extend(book::read(p)),
            ("done", _) => net.lock().paired = std::mem::take(&mut coming),
            ("answer", a) => {
                if let Some((id, word)) = a.split_once(' ')
                    && let Some(q) = net.lock().questions.iter_mut().find(|q| q.0.to_string() == id)
                {
                    q.2 = Some(word == "yes");
                }
            }
            _ => {}
        }
    }
    // Without the monitor there is nobody to ask.
    Ok(())
}

/// Lines from the monitor.
struct Lines<'a> {
    from: &'a File,
    rest: Vec<u8>,
}

impl Iterator for Lines<'_> {
    type Item = String;
    fn next(&mut self) -> Option<String> {
        loop {
            if let Some(end) = self.rest.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.rest.drain(..=end).collect();
                return String::from_utf8(line[..end].to_vec()).ok();
            }
            let mut buf = [0; 1024];
            match self.from.read(&mut buf) {
                Err(e) if e == -err::EINTR => {}
                Ok(n) if n > 0 => self.rest.extend(&buf[..n]),
                _ => return None,
            }
        }
    }
}

/// Runs something when it goes away, however a thread leaves.
struct After<F: FnMut()>(F);

impl<F: FnMut()> Drop for After<F> {
    fn drop(&mut self) {
        (self.0)();
    }
}

fn address(a: SocketAddr) -> (Addr, u16) {
    let ip = match a.ip() {
        IpAddr::V4(a) => Addr::V4(a.octets()),
        IpAddr::V6(a) => Addr::V6(a.octets()),
    };
    (ip, a.port())
}

impl Net {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn now(&self) -> u64 {
        self.began.elapsed().as_millis() as u64
    }

    fn tell(&self, line: &str) {
        let _ = self.channel.write_all(format!("{line}\n").as_bytes());
    }

    fn is_paired(&self, key: &Key) -> bool {
        self.lock().paired.iter().any(|p| p.key == *key)
    }

    // ---- Who is around ----

    fn announcement(&self, asks: bool) -> Vec<u8> {
        Announcement { asks, port: PORT, key: self.pinned.public(), name: self.lock().name.clone() }.encode()
    }

    /// Tells everybody on the network that this machine is there.
    fn announce(&self, asks: bool) {
        let (Some(udp), bytes) = (&self.udp, self.announcement(asks)) else { return };
        for to in EVERYBODY {
            // Without a network there is nobody to tell.
            let _ = udp.send_to(&bytes, (to, PORT));
        }
    }

    fn hear_others(&self) {
        let Some(udp) = &self.udp else { return };
        let mut next = Instant::now();
        let mut first = true;
        let mut buf = [0; announce::MOST + 1];
        loop {
            if Instant::now() >= next {
                self.announce(first);
                // The network may not be up yet at the first one.
                next = Instant::now() + if first { Duration::from_secs(8) } else { ANNOUNCE };
                first = false;
            }
            let _ = udp.set_read_timeout(Some(next.saturating_duration_since(Instant::now()).max(Duration::from_millis(1))));
            let Ok((n, from)) = udp.recv_from(&mut buf) else {
                // Also when the network fails at once.
                if Instant::now() < next {
                    thread::sleep(Duration::from_millis(100));
                }
                continue;
            };
            let Some(a) = Announcement::decode(&buf[..n]).filter(|a| a.key != self.pinned.public()) else { continue };
            let now = self.now();
            let mut inner = self.lock();
            let known = inner.paired.iter().any(|p| p.key == a.key);
            inner.around.heard(&a, from, known, now);
            let answers = a.asks && inner.answers.take(now);
            drop(inner);
            if answers {
                let _ = udp.send_to(&self.announcement(false), from);
            }
        }
    }

    // ---- Others that connect ----

    fn accept(self: Arc<Self>, listener: &TcpListener) {
        loop {
            let (stream, from) = match listener.accept(usize::MAX) {
                Ok(c) => c,
                Err(_) => {
                    thread::sleep(Duration::from_millis(100));
                    continue;
                }
            };
            let from = match from {
                Addr::V4(a) => IpAddr::from(a),
                Addr::V6(a) => IpAddr::from(a),
            };
            let mut inner = self.lock();
            if inner.from.len() >= MOST_IN || inner.from.iter().filter(|f| **f == from).count() >= MOST_FROM_ONE {
                continue;
            }
            inner.from.push(from);
            drop(inner);
            let net = self.clone();
            let started = thread::Builder::new().spawn(move || {
                let _place = After(|| {
                    let mut inner = net.lock();
                    if let Some(i) = inner.from.iter().position(|f| *f == from) {
                        inner.from.swap_remove(i);
                    }
                });
                // Its errors are the other side's matter.
                let _ = net.visitor(stream);
            });
            if started.is_err() {
                let mut inner = self.lock();
                if let Some(i) = inner.from.iter().position(|f| *f == from) {
                    inner.from.swap_remove(i);
                }
            }
        }
    }

    fn visitor(self: &Arc<Self>, stream: TcpStream) -> Done {
        let link = self.pinned.accept().map_err(|_| Fail::Gone)?;
        let mut wire = Wire::secure(stream, link, HANDSHAKE)?;
        let Wire::Net(_, link) = &wire else { return Err(Fail::Odd) };
        let key = link.peer().filter(|k| *k != self.pinned.public()).ok_or(Fail::Odd)?;
        let first = wire.recv(STEP)?;
        let known = self.is_paired(&key);
        let refused = match first {
            Message::Pair { name } => self.meet(&mut wire, key, name),
            _ if !known => Err(Why::Stranger),
            Message::Send { name, folder, files, bytes } => self.receive(&mut wire, key, Coming { name, folder, files, bytes }),
            Message::List { path } => self.list(&mut wire, &path),
            Message::Get { path } => self.give(&mut wire, &path),
            run @ Message::Run { .. } => return self.command(wire, key, run),
            _ => Err(Why::Odd),
        };
        if let Err(why) = refused {
            wire.send(&Message::Refuse(why))?;
        }
        wire.close();
        Ok(())
    }

    /// Asks the user, and waits for the answer as long as the other side does. `Err` if it is no.
    fn question(&self, wire: &mut Wire, key: Key, what: What, mut early: impl FnMut(Message) -> bool) -> Result<u32, Why> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        {
            let mut inner = self.lock();
            // One machine cannot fill the screen, and strangers cannot keep the paired ones out.
            if inner.questions.iter().any(|q| q.1 == key) || inner.questions.len() >= 4 {
                return Err(Why::Busy);
            }
            inner.questions.push((id, key, None));
        }
        let _over = After(|| {
            self.lock().questions.retain(|q| q.0 != id);
        });
        self.tell(&format!("ask {}", Question { id, what }.line()));
        let until = Instant::now() + Duration::from_secs(ANSWER_SECS);
        let mut told = Instant::now();
        let answer = loop {
            let answer = self.lock().questions.iter().find(|q| q.0 == id).and_then(|q| q.2);
            if answer.is_some() || Instant::now() >= until {
                break answer;
            }
            if told.elapsed() > Duration::from_secs(5) {
                let _ = wire.send(&Message::Alive);
                told = Instant::now();
            }
            match wire.recv(Duration::from_millis(300)) {
                Err(Fail::Late) => {}
                Ok(m) => {
                    if !early(m) {
                        break None;
                    }
                }
                // It has gone or changed its mind.
                Err(_) => break None,
            }
        };
        match answer {
            Some(true) => Ok(id),
            Some(false) => Err(Why::No),
            None => {
                self.tell(&format!("forget {id}"));
                Err(Why::Silence)
            }
        }
    }

    fn meet(&self, wire: &mut Wire, key: Key, name: String) -> Result<(), Why> {
        let odd = |_| Why::Odd;
        let now = self.now();
        let own = {
            let mut inner = self.lock();
            if !inner.pairing.take(now) {
                return Err(Why::Busy);
            }
            inner.name.clone()
        };
        let keys = pair::Keys { asking: key, asked: self.pinned.public() };
        let mine = nonce();
        wire.send(&Message::Commit { name: own, commitment: pair::commitment(&keys, &mine) }).map_err(odd)?;
        let Ok(Message::Nonce(theirs)) = wire.recv(STEP) else { return Err(Why::Odd) };
        wire.send(&Message::Nonce(mine)).map_err(odd)?;
        let code = pair::code(&keys, &theirs, &mine);
        let mut same = false;
        let id = self.question(wire, key, What::Pair { key, code, name }, |m| {
            // The user of the other machine may be faster.
            let first = m == Message::Same && !same;
            same |= first;
            first
        })?;
        let agreed = same || matches!(wire.recv(Duration::from_secs(ANSWER_SECS)), Ok(Message::Same));
        if !agreed || wire.send(&Message::Same).is_err() {
            self.tell(&format!("forget {id}"));
            return Err(Why::Silence);
        }
        self.tell(&format!("paired {id}"));
        Ok(())
    }

    fn receive(&self, wire: &mut Wire, key: Key, c: Coming) -> Result<(), Why> {
        let now = self.now();
        if !self.lock().sending.entry(key).or_insert_with(|| Limit::new(10, 10 * MINUTE)).take(now) {
            return Err(Why::Busy);
        }
        c.fits(RECEIVED)?;
        let what = What::File { from: key, files: c.files, bytes: c.bytes, folder: c.folder, name: c.name.clone() };
        let id = self.question(wire, key, what, |_| false)?;
        self.tell(&format!("forget {id}"));
        if wire.send(&Message::Go).is_err() {
            return Ok(());
        }
        // It tells the other side by itself what went wrong.
        if let Ok(name) = c.take(wire, RECEIVED, &key, |_| ()) {
            self.tell(&format!("received {} {name}", hex(&key)));
        }
        Ok(())
    }

    /// The path of something in the shared folder. No part of it is a link; the sandbox would not let
    /// one lead out either.
    fn shared(&self, path: &str) -> Result<String, Why> {
        let mut at = self.share.clone().ok_or(Why::NotThere)?;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            at = fs::join(&at, part);
            if part.starts_with('.') || !fs::lstat(&at).is_ok_and(|s| s.is_link == 0) {
                return Err(Why::NotThere);
            }
        }
        Ok(at)
    }

    fn list(&self, wire: &mut Wire, path: &str) -> Result<(), Why> {
        let folder = self.shared(path)?;
        let mut all = fs::read_dir(&folder).map_err(|_| Why::NotThere)?;
        all.retain(|e| !e.name().starts_with('.') && peers::names::is_file(e.name()));
        all.sort_by(|a, b| (b.is_dir, a.name()).cmp(&(a.is_dir, b.name())));
        for e in all.iter().take(MOST_ITEMS) {
            let Ok(st) = fs::lstat(&fs::join(&folder, e.name())) else { continue };
            if st.is_link == 0 {
                let item = Message::Item { name: e.name().into(), folder: st.is_dir != 0, size: st.size };
                wire.send(&item).map_err(|_| Why::Failed)?;
            }
        }
        wire.send(&Message::End).map_err(|_| Why::Failed)
    }

    fn give(&self, wire: &mut Wire, path: &str) -> Result<(), Why> {
        let offer = Offer::new(&self.shared(path)?, false).map_err(|_| Why::NotThere)?;
        wire.send(&offer.message()).map_err(|_| Why::Failed)?;
        // The other side looks whether it has room, which can take its user a moment.
        if matches!(wire.recv(files::PATIENCE), Ok(Message::Go)) {
            let _ = offer.give(wire, |_| ());
        }
        Ok(())
    }

    /// The command runs in a process of its own, which asks for the password: this one only carries
    /// what both say.
    fn command(&self, mut wire: Wire, key: Key, run: Message) -> Done {
        let now = self.now();
        let wrong = || Limit::new(5, 10 * MINUTE);
        // It counts until the password was right, so that many at once are no way around.
        if !self.lock().wrong.entry(key).or_insert_with(wrong).take(now) {
            wire.send(&Message::Refuse(Why::Busy))?;
            wire.close();
            return Ok(());
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (send, wait) = channel();
        self.lock().sessions.insert(id, send);
        self.tell(&format!("session {id}"));
        let helper = wait.recv_timeout(STEP);
        self.lock().sessions.remove(&id);
        let first = helper.map_err(|_| Fail::Refused(Why::Busy)).and_then(|file| {
            let mut near = Wire::local(file);
            near.send(&run)?;
            // A wrong password takes a second, and so does each that came before it.
            near.recv(Duration::from_secs(30)).map(|m| (near, m))
        });
        if !matches!(first, Err(Fail::Refused(Why::Login))) {
            self.lock().wrong.entry(key).or_insert_with(wrong).undo();
        }
        match first {
            Ok((near, m)) => {
                wire.send(&m)?;
                let Some((file, rest)) = near.into_local() else { return Err(Fail::Odd) };
                wire.carry(file, &rest, || self.is_paired(&key))
            }
            Err(e) => {
                let why = if let Fail::Refused(w) = e { w } else { Why::Failed };
                wire.send(&Message::Refuse(why))?;
                wire.close();
                Ok(())
            }
        }
    }

    // ---- Programs on this machine ----

    fn serve(self: Arc<Self>, door: usize) {
        loop {
            let Ok(fd) = accept_near(door) else {
                thread::sleep(Duration::from_millis(100));
                continue;
            };
            let file = File::from_fd(fd);
            if !may_ask(fd) || self.lock().out >= MOST_OUT {
                let _ = file.write_all(b"error too much at once, or not allowed\n");
                continue;
            }
            self.lock().out += 1;
            let net = self.clone();
            let started = thread::Builder::new().spawn(move || {
                let _place = After(|| net.lock().out -= 1);
                net.client(file);
            });
            if started.is_err() {
                self.lock().out -= 1;
            }
        }
    }

    fn client(&self, file: File) {
        let Some(line) = read_line(&file, STEP) else { return };
        let (word, rest) = line.split_once(' ').unwrap_or((&line, ""));
        let opened = match word {
            "around" => {
                let now = self.now();
                let line = |s: &peers::around::Seen| s.addresses.first().map(|a| format!("{} {} {}\n", hex(&s.key), a.0, s.name));
                let text: String = self.lock().around.list(now).iter().filter_map(line).collect();
                let _ = file.write_all(format!("ok\n{text}").as_bytes());
                return self.announce(true);
            }
            "session" if local::peer_user(file.fd()) == Ok(user::ROOT) => {
                let waits = rest.parse().ok().and_then(|id: u32| self.lock().sessions.remove(&id));
                if let Some(w) = waits {
                    let _ = w.send(file);
                }
                return;
            }
            "open" => unhex(rest).ok_or("this was not understood".into()).and_then(|key| self.open(key, true)),
            "meet" => match unhex(rest) {
                Some(key) => self.open(key, false),
                None => host_port(rest).ok_or("this is no address".into()).and_then(|(host, port)| dial(&self.pinned, &resolve(host, port)?, None)),
            },
            _ => Err("this was not understood".into()),
        };
        match opened {
            Ok((key, wire)) if key != self.pinned.public() => {
                if file.write_all(format!("ok {}\n", hex(&key)).as_bytes()).is_ok() {
                    let _ = wire.carry(file, &[], || word == "meet" || self.is_paired(&key));
                }
            }
            Ok(_) => _ = file.write_all(b"error this is the machine itself\n"),
            Err(e) => _ = file.write_all(format!("error {e}\n").as_bytes()),
        }
    }

    /// Connects to a machine whose key is known, wherever it was heard.
    fn open(&self, key: Key, paired: bool) -> Result<(Key, Wire), String> {
        let now = self.now();
        let (mut all, by_hand) = {
            let mut inner = self.lock();
            let p = inner.paired.iter().find(|p| p.key == key).cloned();
            if paired && p.is_none() {
                return Err("this machine is not paired".into());
            }
            let all: Vec<SocketAddr> =
                inner.around.list(now).iter().find(|s| s.key == key).map(|s| s.addresses.iter().map(|a| a.0).collect()).unwrap_or_default();
            (all, p.and_then(|p| p.address))
        };
        if let Some((host, port)) = by_hand.as_deref().and_then(host_port) {
            // The name may not be known now, while the machine is on this network.
            all.extend(resolve(host, port).unwrap_or_default());
        }
        if all.is_empty() {
            return Err("this machine is not to be seen on the network".into());
        }
        dial(&self.pinned, &all, Some(key))
    }
}

/// The next local connection, one that never makes its thread wait.
fn accept_near(door: usize) -> Result<usize, isize> {
    let mut fds = [abi::PollFd { fd: door as i32, events: abi::poll::IN, revents: 0 }];
    fs::poll(&mut fds, None)?;
    local::accept(door, local::NONBLOCK)
}

fn resolve(host: &str, port: u16) -> Result<Vec<SocketAddr>, String> {
    (host, port).to_socket_addrs().map(Iterator::collect).map_err(|_| format!("there is no address for {host}"))
}

/// Tries the addresses one after the other. Whoever has not the wanted key gets nothing.
fn dial(pinned: &Pinned, all: &[SocketAddr], wanted: Option<Key>) -> Result<(Key, Wire), String> {
    let mut why = "the machine does not answer".to_owned();
    for a in all {
        let (ip, port) = address(*a);
        let Ok(stream) = TcpStream::connect_addr(ip, port) else { continue };
        let link = pinned.connect(wanted).map_err(|_| "TLS does not begin")?;
        match Wire::secure(stream, link, HANDSHAKE) {
            Ok(wire) => {
                if let Wire::Net(_, link) = &wire
                    && let Some(key) = link.peer()
                {
                    return Ok((key, wire));
                }
            }
            Err(Fail::Odd) if wanted.is_some() => why = "a machine answers there that has another key".into(),
            Err(_) => {}
        }
    }
    Err(why)
}
