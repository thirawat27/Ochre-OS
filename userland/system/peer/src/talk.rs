//! Sending and getting messages, over the encrypted connection or over a local one that the service
//! carries through it.

use std::time::{Duration, Instant};

use abi::{PollFd, err, poll};
use peers::wire::{Message, Why};
use rt::fs::{self, File};
use rt::net::TcpStream;
use tls::pinned::Link;

/// Whoever takes nothing for so long is let go.
const STUCK: Duration = Duration::from_secs(60);
/// A carried connection on which nothing comes for so long is over. Both ends speak more often.
const SILENT: Duration = Duration::from_secs(150);
/// So much may wait in each direction.
const MOST: usize = 64 * 1024;
const PIECE: usize = 16 * 1024;

#[derive(Debug)]
pub enum Fail {
    /// The other side has gone.
    Gone,
    /// It did not answer in time.
    Late,
    /// What it sent is no message, or not the one that belongs here.
    Odd,
    Refused(Why),
    /// Something on this side.
    Own(String),
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Fail::Gone => "the connection ended",
            Fail::Late => "the other machine does not answer",
            Fail::Odd => "the other machine sent something that is not understood",
            Fail::Refused(w) => w.text(),
            Fail::Own(e) => e,
        })
    }
}

impl From<isize> for Fail {
    fn from(e: isize) -> Self {
        Fail::Own(crate::why(e))
    }
}

pub type Done<T = ()> = Result<T, Fail>;

pub enum Wire {
    Net(TcpStream, Box<Link>),
    /// A local connection, and what has come and is not used yet.
    Local(File, Vec<u8>),
}

/// Waits for `events` on one descriptor. False if they did not come in time.
fn wait(fd: usize, events: u16, until: Instant) -> bool {
    let mut fds = [PollFd { fd: fd as i32, events, revents: 0 }];
    let left = until.saturating_duration_since(Instant::now());
    fs::poll(&mut fds, Some(left.as_millis() as u64 + u64::from(!left.is_zero()))).is_ok_and(|n| n > 0)
}

fn later(e: isize) -> bool {
    e == -err::EAGAIN || e == -err::EINTR || e == -err::ETIMEDOUT
}

impl Wire {
    pub fn local(file: File) -> Wire {
        Wire::Local(file, Vec::new())
    }

    /// Goes through the handshake: afterwards each side has proved its key.
    pub fn secure(stream: TcpStream, link: Link, within: Duration) -> Result<Wire, Fail> {
        stream.set_nonblocking()?;
        let mut w = Wire::Net(stream, Box::new(link));
        let until = Instant::now() + within;
        loop {
            w.flush()?;
            let Wire::Net(_, link) = &w else { unreachable!() };
            if link.is_ready() {
                return Ok(w);
            }
            w.fill(until)?;
        }
    }

    pub fn fd(&self) -> usize {
        match self {
            Wire::Net(s, _) => s.fd(),
            Wire::Local(f, _) => f.fd(),
        }
    }

    /// Waits for more bytes.
    fn fill(&mut self, until: Instant) -> Done {
        if !wait(self.fd(), poll::IN, until) {
            return Err(Fail::Late);
        }
        let mut buf = [0; PIECE];
        match self {
            Wire::Net(s, link) => {
                if link.is_closed() {
                    return Err(Fail::Gone);
                }
                match s.recv(&mut buf) {
                    Ok(0) => return Err(Fail::Gone),
                    Ok(n) => {
                        let done = link.receive(&buf[..n]);
                        if done.is_err() {
                            // It is told why.
                            let _ = self.flush();
                            return Err(Fail::Odd);
                        }
                    }
                    Err(e) if later(e) => {}
                    Err(_) => return Err(Fail::Gone),
                }
            }
            Wire::Local(f, input) => match f.read(&mut buf) {
                Ok(0) => return Err(Fail::Gone),
                Ok(n) => input.extend(&buf[..n]),
                Err(e) if later(e) => {}
                Err(_) => return Err(Fail::Gone),
            },
        }
        Ok(())
    }

    fn flush(&mut self) -> Done {
        let Wire::Net(stream, link) = self else { return Ok(()) };
        let mut until = Instant::now() + STUCK;
        while !link.outgoing().is_empty() {
            match stream.send(link.outgoing()) {
                Ok(n) if n > 0 => {
                    link.sent(n);
                    until = Instant::now() + STUCK;
                }
                Err(e) if !later(e) => return Err(Fail::Gone),
                _ if !wait(stream.fd(), poll::OUT, until) => return Err(Fail::Late),
                _ => {}
            }
        }
        Ok(())
    }

    pub fn send(&mut self, m: &Message) -> Done {
        self.send_bytes(&m.encode())
    }

    fn send_bytes(&mut self, bytes: &[u8]) -> Done {
        match self {
            Wire::Net(_, link) => {
                link.write(bytes).map_err(|_| Fail::Gone)?;
                self.flush()
            }
            Wire::Local(f, _) => f.write_all(bytes).map_err(|_| Fail::Gone),
        }
    }

    /// The next message, if it comes within `time`. A sign of life starts the time again, a refusal
    /// is an error.
    pub fn recv(&mut self, time: Duration) -> Done<Message> {
        let mut until = Instant::now() + time;
        loop {
            let got = match self {
                Wire::Net(_, link) => Message::decode(link.plain()),
                Wire::Local(_, input) => Message::decode(input),
            };
            match got.map_err(|_| Fail::Odd)? {
                Some((m, n)) => {
                    match self {
                        Wire::Net(_, link) => link.taken(n),
                        Wire::Local(_, input) => _ = input.drain(..n),
                    }
                    match m {
                        Message::Alive => until = Instant::now() + time,
                        Message::Refuse(w) => return Err(Fail::Refused(w)),
                        m => return Ok(m),
                    }
                }
                None => self.fill(until)?,
            }
        }
    }

    /// The end of the connection from this side.
    pub fn close(mut self) {
        if let Wire::Net(_, link) = &mut self {
            link.close();
        }
        let _ = self.flush();
    }

    /// Carries everything between this encrypted connection and a local one, until one of them ends.
    /// `first` was read from the local one already. `goes_on` is asked every second.
    pub fn carry(self, local: File, first: &[u8], goes_on: impl Fn() -> bool) -> Done {
        let Wire::Net(stream, mut link) = self else { return Err(Fail::Odd) };
        let gone = |_| Fail::Gone;
        link.write(first).map_err(gone)?;
        let mut heard = Instant::now();
        let (mut buf, mut local_open, mut net_open) = ([0; PIECE], true, true);
        while (local_open || !link.outgoing().is_empty()) && (net_open || !link.plain().is_empty()) {
            let entry = |fd: usize, reads: bool, writes: bool| PollFd {
                // One that is not waited for would tell of its end again and again.
                fd: if reads || writes { fd as i32 } else { -1 },
                events: if reads { poll::IN } else { 0 } | if writes { poll::OUT } else { 0 },
                revents: 0,
            };
            let mut fds = [
                entry(stream.fd(), net_open && link.plain().len() < MOST, !link.outgoing().is_empty()),
                entry(local.fd(), local_open && link.outgoing().len() < MOST, local_open && !link.plain().is_empty()),
            ];
            let _ = fs::poll(&mut fds, Some(1000));
            if !goes_on() || heard.elapsed() > SILENT {
                link.close();
                let _ = stream.send(link.outgoing());
                return Err(Fail::Late);
            }
            let [net, near] = fds.map(|f| f.revents);
            if net & !poll::OUT != 0 && net_open {
                match stream.recv(&mut buf) {
                    Ok(0) => net_open = false,
                    Ok(n) => {
                        heard = Instant::now();
                        net_open = link.receive(&buf[..n]).is_ok() && !link.is_closed();
                    }
                    Err(e) if later(e) => {}
                    Err(_) => net_open = false,
                }
            }
            if near & !poll::OUT != 0 && local_open && link.outgoing().len() < MOST {
                match local.read(&mut buf) {
                    Ok(0) => local_open = false,
                    Ok(n) => link.write(&buf[..n]).map_err(gone)?,
                    Err(e) if later(e) => {}
                    Err(_) => local_open = false,
                }
                if !local_open {
                    link.close();
                }
            }
            if !link.outgoing().is_empty() {
                match stream.send(link.outgoing()) {
                    Ok(n) => link.sent(n),
                    Err(e) if later(e) => {}
                    Err(_) => return Err(Fail::Gone),
                }
            }
            if local_open && !link.plain().is_empty() {
                match local.write(link.plain()) {
                    Ok(n) => link.taken(n),
                    Err(e) if later(e) => {}
                    Err(_) => return Ok(()),
                }
            }
        }
        Ok(())
    }
}

impl Wire {
    /// What came after the last message, for [`Wire::carry`].
    pub fn into_local(self) -> Option<(File, Vec<u8>)> {
        match self {
            Wire::Local(f, rest) => Some((f, rest)),
            Wire::Net(..) => None,
        }
    }
}
