//! `nslookup` and `nc`. `ping` belongs to the terminal itself.

use crate::tool::{Ended, Options, Out, Stop, misuse, run, say, tell};
use std::io::{ErrorKind, IsTerminal, Read};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::time::Duration;

const NSLOOKUP: &str = "nslookup name…
Tells the addresses of names.
  It asks the name server of the network settings; another one, or the name of an address, cannot be asked for.";

pub fn nslookup() {
    run("nslookup", NSLOOKUP, "", |o, out| {
        let server = rt::net::info().dns;
        if server != [0; 4] && !o.rest.is_empty() {
            writeln!(out, "Server:  {}\n", rt::net::fmt_ip(server))?;
        }
        nslookup_with(&o, out)
    });
}

fn nslookup_with(o: &Options, out: Out) -> Ended {
    if o.rest.is_empty() {
        return misuse("which name? Try nslookup --help");
    }
    let mut code = 0;
    for name in &o.rest {
        match addresses(name, 0) {
            Ok(all) => {
                writeln!(out, "Name:    {name}")?;
                all.iter().try_for_each(|a| writeln!(out, "Address: {}", a.ip()))?;
            }
            Err(e) => {
                out.flush()?;
                code = tell("nslookup", &e, 1);
            }
        }
    }
    Ok(code)
}

fn addresses(name: &str, port: u16) -> Result<Vec<SocketAddr>, String> {
    if name.is_empty() {
        return Err("an empty name has no address".into());
    }
    let mut all: Vec<SocketAddr> = (name, port).to_socket_addrs().map_err(|e| format!("{name}: {e}"))?.collect();
    let mut seen = std::collections::HashSet::new();
    all.retain(|a| seen.insert(*a));
    if all.is_empty() { Err(format!("{name}: there is no address")) } else { Ok(all) }
}

const NC: &str = "nc [-v] [-w seconds] host port
nc -z [-v] [-w seconds] host port[-port]
nc -l [-v] port
Sends standard input to a port and writes what comes back (TCP).
  -z only tells which ports are open. Ends with 0 if one is open, else with 1
  -l waits for a connection and talks to whoever comes first
  -w how long to wait for an answer when connecting (5 seconds)   -v tells what happens
Example: nc -z -v example.com 443";

pub fn nc() {
    run("nc", NC, "zvlnw:", |o, out| {
        // Nobody wants to type an end when the other side has gone.
        let typed = std::io::stdin().is_terminal();
        nc_with(&o, Box::new(std::io::stdin()), typed, out)
    });
}

/// The ports of `80` or `20-25`.
fn ports(s: &str) -> Option<(u16, u16)> {
    let (a, b) = s.split_once('-').unwrap_or((s, s));
    let (a, b) = (a.parse().ok()?, b.parse().ok()?);
    (a > 0 && a <= b).then_some((a, b))
}

fn nc_with(o: &Options, from: Box<dyn Read + Send>, typed: bool, out: Out) -> Ended {
    let wait = Duration::try_from_secs_f64(o.number('w', 5.0f64)?).ok().filter(|w| !w.is_zero());
    let Some(wait) = wait else { return misuse("-w: this is no time to wait") };
    let note = |t: String| {
        if o.has('v') {
            tell("nc", &t, 0);
        }
    };
    if o.has('l') {
        let port = if let [p] = &o.rest[..] { ports(p).filter(|p| p.0 == p.1) } else { None };
        let Some((port, _)) = port else { return misuse("nc -l needs one port") };
        let l = TcpListener::bind(("0.0.0.0", port)).or_else(|e| say(format!("port {port}: {e}")))?;
        note(format!("waiting at port {port}"));
        let (s, who) = l.accept()?;
        note(format!("connection from {who}"));
        return talk(s, from, typed, out);
    }
    let [host, range] = &o.rest[..] else { return misuse("a host and a port are needed. Try nc --help") };
    let Some((first, last)) = ports(range) else { return misuse(format!("'{range}' is no port from 1 to 65535")) };
    if !o.has('z') && first != last {
        return misuse("only -z takes more than one port");
    }
    let to = addresses(host, first).or_else(say)?;
    if !o.has('z') {
        let s = connect(&to, wait).or_else(|e| say(format!("{host} port {first}: {e}")))?;
        note(format!("connected to {host} port {first}"));
        return talk(s, from, typed, out);
    }
    let mut any = false;
    for port in first..=last {
        let to: Vec<SocketAddr> = to.iter().map(|a| SocketAddr::new(a.ip(), port)).collect();
        match connect(&to, wait) {
            Ok(_) => {
                any = true;
                writeln!(out, "{host} port {port}: open")?;
                out.flush()?;
            }
            // Of many ports most are closed, and nobody wants to read that.
            Err(e) if first == last || o.has('v') => _ = tell("nc", &format!("{host} port {port}: {e}"), 1),
            Err(_) => {}
        }
    }
    Ok(i32::from(!any))
}

/// Connects to the first address that answers. The system waits as long as it likes, so another
/// thread does that.
fn connect(to: &[SocketAddr], wait: Duration) -> std::io::Result<TcpStream> {
    let mut last = std::io::Error::from(ErrorKind::NotFound);
    for a in to.iter().copied() {
        let (done, result) = std::sync::mpsc::channel();
        std::thread::Builder::new().spawn(move || _ = done.send(TcpStream::connect(a)))?;
        match result.recv_timeout(wait) {
            Ok(Ok(s)) => return Ok(s),
            Ok(Err(e)) => last = e,
            Err(_) => last = std::io::Error::new(ErrorKind::TimedOut, "no answer in time"),
        }
    }
    Err(last)
}

/// Ends when the other side sends nothing more and, unless it is `typed`, all of `from` is sent.
fn talk(mut s: TcpStream, mut from: Box<dyn Read + Send>, typed: bool, out: Out) -> Ended {
    let mut to = s.try_clone()?;
    let sent = std::thread::Builder::new().spawn(move || {
        // `copy` goes on after an interruption. If the other side is gone, reading below tells it.
        let _ = std::io::copy(&mut from, &mut to);
        // The other side sees that nothing more comes, and can still answer.
        let _ = to.shutdown(Shutdown::Write);
    })?;
    let mut buf = vec![0; 16 * 1024];
    loop {
        match s.read(&mut buf) {
            Ok(0) => {
                if !typed {
                    let _ = sent.join();
                }
                return Ok(0);
            }
            Ok(n) => {
                out.write_all(&buf[..n])?;
                out.flush()?;
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(Stop::Say(format!("the connection broke: {e}"), 1)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::test::tried;
    use std::io::Write;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn nc(a: &[&str], text: impl Into<Vec<u8>>) -> (String, i32) {
        let text = std::io::Cursor::new(text.into());
        tried(a, "zvlnw:", |o, out| nc_with(&o, Box::new(text), false, out))
    }

    #[test]
    fn names_have_addresses() {
        let look = |a: &[&str]| tried(a, "", |o, out| nslookup_with(&o, out));
        assert_eq!(look(&["127.0.0.1"]), ("Name:    127.0.0.1\nAddress: 127.0.0.1\n".into(), 0));
        assert_eq!((look(&[]).1, look(&[""]).1), (2, 1));
    }

    #[test]
    fn ports_are_read() {
        assert_eq!(
            [ports("80"), ports("20-25"), ports("0"), ports("9-1"), ports("70000"), ports("-")],
            [Some((80, 80)), Some((20, 25)), None, None, None, None]
        );
        for bad in [&["x"][..], &["127.0.0.1", "1-2"], &["-l"], &["-l", "1-2"], &["-w0", "x", "1"], &["x", "y", "z"]] {
            assert_eq!(nc(bad, "").1, 2, "{bad:?}");
        }
    }

    #[test]
    fn nc_talks_and_looks() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port().to_string();
        let other = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut got = String::new();
            s.read_to_string(&mut got).unwrap();
            s.write_all(format!("<{got}>").as_bytes()).unwrap();
            drop(s);
            // The next one only looks whether the port is open.
            l.accept().unwrap();
        });
        // More than any buffer holds.
        let long = "x".repeat(3_000_000);
        let (got, code) = nc(&["127.0.0.1", &port], long.clone());
        assert!(got == format!("<{long}>") && code == 0);
        assert_eq!(nc(&["-z", "127.0.0.1", &port], ""), (format!("127.0.0.1 port {port}: open\n"), 0));
        other.join().unwrap();
        assert_eq!(nc(&["-z", "-w", "3", "127.0.0.1", &port], "").1, 1);
    }

    #[test]
    fn nc_sends_all_to_one_who_says_nothing() {
        struct Late(Option<&'static [u8]>, Arc<AtomicBool>);
        impl Read for Late {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                std::thread::sleep(Duration::from_millis(300));
                self.1.store(self.0.is_none(), Ordering::SeqCst);
                self.0.take().map_or(Ok(0), |mut t| t.read(buf))
            }
        }
        let read_all = Arc::new(AtomicBool::new(false));
        let late = Box::new(Late(Some(b"late"), read_all.clone()));
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port().to_string();
        let other = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            s.shutdown(Shutdown::Write).unwrap();
            let mut got = String::new();
            s.read_to_string(&mut got).unwrap();
            got
        });
        assert_eq!(tried(&["127.0.0.1", &port], "zvlnw:", |o, out| nc_with(&o, late, false, out)).1, 0);
        // The program ends here, and with it what it did not wait for.
        assert!(read_all.load(Ordering::SeqCst));
        assert_eq!(other.join().unwrap(), "late");
    }

    #[test]
    fn nc_waits_for_a_connection() {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let other = std::thread::spawn(move || {
            let mut s = (0..200).find_map(|_| TcpStream::connect(("127.0.0.1", port)).map_err(|_| std::thread::sleep(Duration::from_millis(20))).ok()).unwrap();
            s.write_all(b"hi").unwrap();
            s.shutdown(Shutdown::Write).unwrap();
            let mut got = String::new();
            s.read_to_string(&mut got).unwrap();
            got
        });
        assert_eq!(nc(&["-l", &port.to_string()], "there"), ("hi".into(), 0));
        assert_eq!(other.join().unwrap(), "there");
    }
}
