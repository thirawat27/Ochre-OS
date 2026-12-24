//! The part of the service that is root: it keeps the key of this machine, the paired ones and what
//! the user chose, passes questions on to the user, and starts the other processes. Requests come
//! from programs of root and of the desktop's user, over a local socket.

use std::time::{Duration, Instant};

use abi::{PollFd, err, poll, user};
use peers::book::{self, Choice, MOST_PAIRED, Paired};
use peers::{Key, names, unhex};
use rt::fs::{self, File};
use rt::{local, proc};

use crate::ask::{CONTROL, MOST_LINE, NET, Question, RECEIVED, State, What};

const SELF: &str = "/sys/apps/peerd";
const HOME: &str = "/home/.ochre/peer";
const KEY: &str = "/home/.ochre/peer/key";
const PAIRED: &str = "/home/.ochre/peer/paired";
const CHOICE: &str = "/home/.ochre/peer/choice";
/// Whose files are shared and received, and who answers the questions.
const USER: (u32, u32) = (user::DEFAULT_UID, user::DEFAULT_GID);
const MOST_QUESTIONS: usize = 4;
const MOST_SESSIONS: usize = 8;
/// A program here has so long to say what it wants.
const ASK: Duration = Duration::from_secs(2);
const NOTHING: &str = "/dev/null";

struct Net {
    pid: u32,
    channel: File,
    /// What came of a line that is not whole.
    line: Vec<u8>,
}

struct Monitor {
    secret: [u8; 32],
    own: Key,
    choice: Choice,
    paired: Vec<Paired>,
    net: Net,
    /// The listener for the one at the network, kept for when it is started again.
    door: usize,
    questions: Vec<(Question, Option<bool>)>,
    sessions: Vec<u32>,
    /// Other processes, whose end nobody waits for.
    others: Vec<u32>,
}

/// Those who may ask: root and the user of the desktop. Others have no part in it.
pub fn may_ask(fd: usize) -> bool {
    matches!(local::peer_user(fd), Ok(user::ROOT | user::DEFAULT_UID))
}

pub fn run() -> Result<(), String> {
    if rt::user::uid() != user::ROOT {
        return Err("the service manager starts this: service enable peer".into());
    }
    let door = local::listen(NET, 32).map_err(crate::why)?;
    let control = local::listen(CONTROL, 16).map_err(crate::why)?;
    for folder in ["/home/.ochre", HOME] {
        let _ = fs::mkdir(folder);
        rt::user::chmod(folder, 0o700).map_err(crate::why)?;
    }
    if fs::mkdir(RECEIVED).is_ok() {
        rt::user::chown(RECEIVED, USER.0, USER.1).map_err(crate::why)?;
    }
    let secret = secret()?;
    let own = tls::pinned::public_key(&secret);
    let choice = Choice::read(&small(CHOICE));
    let paired = book::read(&small(PAIRED));
    let net = Net::start(door, &secret, &choice, &paired, &own)?;
    let mut m = Monitor { secret, own, choice, paired, net, door, questions: Vec::new(), sessions: Vec::new(), others: Vec::new() };
    loop {
        let entry = |fd: usize| PollFd { fd: fd as i32, events: poll::IN, revents: 0 };
        let mut fds = [entry(control), entry(m.net.channel.fd())];
        // Now and then for processes that have ended.
        let busy = !m.sessions.is_empty() || !m.others.is_empty();
        let _ = fs::poll(&mut fds, busy.then_some(5000));
        let over = |pid: &u32| matches!(proc::wait_timeout(*pid, 0), Err(e) if e == -err::ETIMEDOUT || e == -err::EINTR);
        m.sessions.retain(over);
        m.others.retain(over);
        if fds[1].revents != 0 {
            m.listen()?;
        }
        if fds[0].revents != 0
            && let Ok(fd) = local::accept(control, local::NONBLOCK)
        {
            m.answer(File::from_fd(fd));
        }
    }
}

/// The private key of this machine. Made at the first start.
fn secret() -> Result<[u8; 32], String> {
    match fs::read(KEY) {
        // A damaged one is not replaced silently: all paired machines would refuse the new one.
        Ok(k) => k.try_into().map_err(|_| format!("{KEY} is damaged; without it a new key is made, and every machine has to be paired again")),
        Err(e) if e == -err::ENOENT => {
            let mut k = [0; 32];
            rt::random_fill(&mut k);
            keep(KEY, &k)?;
            println!("made a key for this machine");
            Ok(k)
        }
        Err(e) => Err(format!("{KEY}: {}", crate::why(e))),
    }
}

/// Writes a file that only root can read, in place of the old one.
fn keep(path: &str, bytes: &[u8]) -> Result<(), String> {
    let new = format!("{path}.new");
    let _ = fs::remove(&new);
    let write = || {
        let f = File::create(&new)?;
        rt::user::chmod(&new, 0o600)?;
        f.write_all(bytes)?;
        f.sync()?;
        fs::rename(&new, path)
    };
    write().map_err(|e| format!("cannot keep {path}: {}", crate::why(e)))
}

fn small(path: &str) -> String {
    fs::stat(path).ok().filter(|s| s.size <= 64 * 1024).and_then(|_| fs::read_to_string(path).ok()).unwrap_or_default()
}

/// The name that this machine tells others.
fn own_name(choice: &Choice, own: &Key) -> String {
    choice.name.clone().unwrap_or_else(|| format!("Ochre {}", &peers::hex(own)[..4]))
}

/// Starts a program of the service as the user.
fn as_user(args: &[&str], stdio: [i32; 3]) -> Result<u32, isize> {
    proc::spawn_as(SELF, args, "/home", stdio, &[("USER", "user"), ("HOME", "/home")], USER)
}

/// With nothing to read, and what it writes goes to the log.
fn quietly(start: impl FnOnce([i32; 3]) -> Result<u32, isize>) -> Result<u32, isize> {
    let nothing = File::open(NOTHING, abi::open::READ)?;
    start([nothing.fd() as i32, 1, 2])
}

impl Net {
    fn start(door: usize, secret: &[u8; 32], choice: &Choice, paired: &[Paired], own: &Key) -> Result<Net, String> {
        let (ours, theirs) = local::pair(0).map_err(crate::why)?;
        let (channel, theirs) = (File::from_fd(ours), File::from_fd(theirs));
        let pid = as_user(&["net"], [theirs.fd() as i32, door as i32, 2]).map_err(crate::why)?;
        let net = Net { pid, channel, line: Vec::new() };
        net.tell(&format!("key {}", peers::hex(secret)));
        // A shared folder that is a link, or not there, is not shared.
        if let Some(s) = choice.share.as_ref().filter(|s| fs::lstat(s).is_ok_and(|s| s.is_dir != 0 && s.is_link == 0)) {
            net.tell(&format!("share {s}"));
        }
        net.trust(paired);
        net.tell(&format!("name {}", own_name(choice, own)));
        net.tell("go");
        Ok(net)
    }

    /// If it has gone, the next look at the channel tells it.
    fn tell(&self, line: &str) {
        let _ = self.channel.write_all(format!("{line}\n").as_bytes());
    }

    fn trust(&self, paired: &[Paired]) {
        self.tell("paired");
        for l in book::write(paired).lines() {
            self.tell(&format!("pair {l}"));
        }
        self.tell("done");
    }
}

impl Monitor {
    fn state(&self) -> State {
        State {
            name: own_name(&self.choice, &self.own),
            key: self.own,
            share: self.choice.share.clone(),
            paired: self.paired.clone(),
            questions: self.questions.iter().filter(|q| q.1.is_none()).map(|q| q.0.clone()).collect(),
        }
    }

    // ---- The one at the network ----

    fn listen(&mut self) -> Result<(), String> {
        let mut buf = [0; 1024];
        let n = self.net.channel.read(&mut buf).unwrap_or(0);
        if n == 0 {
            // The service manager starts all of it again.
            return Err("the process at the network has ended".into());
        }
        self.net.line.extend(&buf[..n]);
        while let Some(end) = self.net.line.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.net.line.drain(..=end).collect();
            match std::str::from_utf8(&line[..end]) {
                Ok(l) => self.hear(l),
                Err(_) => return Err("the process at the network said something odd".into()),
            }
        }
        if self.net.line.len() > MOST_LINE { Err("the process at the network said too much".into()) } else { Ok(()) }
    }

    /// What that process may want. It talks to strangers, so nothing of this gives it more than it
    /// has: it can make the user be asked, and start what asks for a password itself.
    fn hear(&mut self, line: &str) {
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        let id = rest.parse::<u32>().ok();
        match word {
            "ask" => {
                let Some(q) = Question::parse(rest) else { return };
                let known = match &q.what {
                    What::Pair { key, .. } => *key != self.own,
                    What::File { from, .. } => self.paired.iter().any(|p| p.key == *from),
                };
                if !known || self.questions.len() >= MOST_QUESTIONS || self.questions.iter().any(|o| o.0.id == q.id) {
                    return self.net.tell(&format!("answer {} no", q.id));
                }
                println!("a question for the user: {}", self.words(&q));
                // In the text mode there is no window; 'peer requests' shows it.
                if let Ok(pid) = quietly(|s| as_user(&["ask", &q.id.to_string()], s)) {
                    self.others.push(pid);
                }
                self.questions.push((q, None));
            }
            "forget" => self.questions.retain(|q| Some(q.0.id) != id),
            // Both users have said yes. Only what this user has seen is kept.
            "paired" => {
                let Some(i) = self.questions.iter().position(|q| Some(q.0.id) == id) else { return };
                let (q, answer) = self.questions.remove(i);
                if let (What::Pair { key, name, .. }, Some(true)) = (q.what, answer)
                    && let Err(e) = self.add(Paired { key, name, address: None })
                {
                    println!("{e}");
                }
            }
            "session" => {
                let Some(id) = id else { return };
                if self.sessions.len() < MOST_SESSIONS
                    && let Ok(pid) = quietly(|s| proc::spawn_ex(SELF, &["session", &id.to_string()], "/", s))
                {
                    self.sessions.push(pid);
                }
            }
            "received" => {
                let Some((key, name)) = rest.split_once(' ') else { return };
                let from = unhex(key).and_then(|k| self.paired.iter().find(|p| p.key == k)).map(|p| p.name.clone());
                if let Some(from) = from.filter(|_| names::is_file(name)) {
                    println!("received from {from}: {name}");
                    self.others.extend(quietly(|s| as_user(&["received", &from, name], s)));
                }
            }
            _ => {}
        }
    }

    fn words(&self, q: &Question) -> String {
        match &q.what {
            What::Pair { name, .. } => format!("{name} wants to be paired"),
            What::File { from, name, .. } => format!("{} wants to send {name}", self.state().name_of(from).unwrap_or("?")),
        }
    }

    // ---- The user ----

    fn answer(&mut self, client: File) {
        if !may_ask(client.fd()) {
            let _ = client.write_all(b"error\nonly root and the user of the desktop may do this\n");
            return;
        }
        let Some(line) = read_line(&client, ASK) else { return };
        let (first, text) = match self.obey(&line) {
            Ok(t) => ("ok", t),
            Err(t) => ("error", t),
        };
        let _ = client.write_all(format!("{first}\n{text}\n").as_bytes());
    }

    fn obey(&mut self, line: &str) -> Result<String, String> {
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        let done = |r: Result<(), String>| r.map(|()| String::new());
        match word {
            "state" => Ok(self.state().text()),
            "name" => {
                if !names::is_machine(rest) {
                    return Err(format!("a name has 1 to {} bytes and no odd signs", names::MOST_NAME));
                }
                self.choose(Choice { name: Some(rest.into()), ..self.choice.clone() })?;
                self.net.tell(&format!("name {rest}"));
                Ok(String::new())
            }
            "share" => {
                if !book::is_folder(rest) {
                    return Err("only a folder below /home or /usb can be shared, and no hidden one".into());
                }
                if !fs::lstat(rest).is_ok_and(|s| s.is_dir != 0 && s.is_link == 0) {
                    return Err(format!("{rest} is no folder"));
                }
                self.choose(Choice { share: Some(rest.into()), ..self.choice.clone() })?;
                done(self.again())
            }
            "unshare" => {
                self.choose(Choice { share: None, ..self.choice.clone() })?;
                done(self.again())
            }
            "add" => {
                let p = book::read(rest).pop().filter(|p| p.key != self.own).ok_or("this was not understood")?;
                done(self.add(p))
            }
            "remove" => {
                let key = unhex(rest).ok_or("this was not understood")?;
                let left: Vec<_> = self.paired.iter().filter(|p| p.key != key).cloned().collect();
                if left.len() == self.paired.len() {
                    return Err("this machine is not paired".into());
                }
                done(self.trust(left))
            }
            "answer" => {
                let (id, word) = rest.split_once(' ').ok_or("this was not understood")?;
                let yes = match word {
                    "yes" => true,
                    "no" => false,
                    _ => return Err("the answer is yes or no".into()),
                };
                let q = self.questions.iter_mut().find(|q| q.0.id.to_string() == id && q.1.is_none());
                q.ok_or("this question is not open any more")?.1 = Some(yes);
                self.net.tell(&format!("answer {id} {word}"));
                if !yes {
                    self.questions.retain(|q| q.0.id.to_string() != id);
                }
                Ok(String::new())
            }
            _ => Err("this was not understood".into()),
        }
    }

    fn choose(&mut self, c: Choice) -> Result<(), String> {
        keep(CHOICE, c.write().as_bytes())?;
        self.choice = c;
        Ok(())
    }

    fn add(&mut self, p: Paired) -> Result<(), String> {
        let mut all: Vec<_> = self.paired.iter().filter(|o| o.key != p.key).cloned().collect();
        if all.len() >= MOST_PAIRED {
            return Err(format!("no more than {MOST_PAIRED} machines can be paired"));
        }
        println!("paired with {}", p.name);
        all.push(p);
        self.trust(all)
    }

    fn trust(&mut self, all: Vec<Paired>) -> Result<(), String> {
        keep(PAIRED, book::write(&all).as_bytes())?;
        self.paired = all;
        self.net.trust(&self.paired);
        Ok(())
    }

    /// Another folder needs another sandbox, so the one at the network starts again. What is under
    /// way breaks off.
    fn again(&mut self) -> Result<(), String> {
        let _ = proc::kill(self.net.pid);
        let _ = proc::wait_timeout(self.net.pid, 5000);
        self.questions.clear();
        self.net = Net::start(self.door, &self.secret, &self.choice, &self.paired, &self.own)?;
        Ok(())
    }
}

/// One line from a local program that has so long for it.
pub fn read_line(from: &File, time: Duration) -> Option<String> {
    let until = Instant::now() + time;
    let mut line = Vec::new();
    let mut one = [0];
    // Byte by byte: what follows may belong to a connection.
    while line.len() < MOST_LINE {
        let mut fds = [PollFd { fd: from.fd() as i32, events: poll::IN, revents: 0 }];
        let left = until.saturating_duration_since(Instant::now()).as_millis() as u64;
        if !fs::poll(&mut fds, Some(left)).is_ok_and(|n| n > 0) || from.read(&mut one) != Ok(1) {
            return None;
        }
        if one[0] == b'\n' {
            return String::from_utf8(line).ok();
        }
        line.push(one[0]);
    }
    None
}
