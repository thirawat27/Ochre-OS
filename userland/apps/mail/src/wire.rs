//! Connections to servers. They are always encrypted: from the start, or before anything about the
//! user is said (`STARTTLS`). There is no way to turn that off.

use alovira::tr;
use rt::net::{TcpStream, TlsStream, resolve_any, tls_config};

use crate::code::clean;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Safety {
    #[default]
    Tls,
    StartTls,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Server {
    pub host: String,
    pub port: u16,
    pub safety: Safety,
}

/// Why something did not work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// No connection, or it broke.
    Offline(String),
    /// The server does not take the name or the password.
    Password(String),
    /// The server does not do it, and says why.
    Refused(String),
    /// The server says something that makes no sense.
    Odd(&'static str),
}

impl Trouble {
    pub fn text(&self) -> String {
        let with = |s: &str, why: &str| if why.is_empty() { tr(s).to_owned() } else { format!("{} ({why})", tr(s)) };
        match self {
            Self::Offline(e) => with("There is no connection to the mail server.", e),
            Self::Password(e) => with("The mail server does not accept the name or the password.", e),
            Self::Refused(e) => with("The mail server refused.", e),
            Self::Odd(e) => with("The mail server did not answer as it should.", e),
        }
    }
}

pub type Result<T> = std::result::Result<T, Trouble>;

/// The words of a server for the user.
pub fn said(bytes: &[u8]) -> String {
    let s = clean(&String::from_utf8_lossy(bytes));
    if s.chars().count() > 200 { s.chars().take(200).chain(['…']).collect() } else { s }
}

pub trait Stream: Send {
    /// 0 at the end.
    fn read(&mut self, buf: &mut [u8]) -> Result<usize>;
    fn write(&mut self, data: &[u8]) -> Result<()>;
    /// The same connection, encrypted from here on.
    fn secure(self: Box<Self>, host: &str) -> Result<Box<dyn Stream>>;
}

/// Opens a connection. Tests have their own.
pub type Dial = fn(&Server) -> Result<Box<dyn Stream>>;

struct Plain(TcpStream);
struct Secure(TlsStream);

fn net(e: isize) -> Trouble {
    Trouble::Offline(abi::err::name(e).into())
}

fn unsafe_link(e: tls::Error) -> Trouble {
    let kind = e.kind();
    Trouble::Offline(if kind.is_certificate() { format!("{}: {e}", tr("the certificate of the server is wrong")) } else { e.to_string() })
}

impl Stream for Plain {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        self.0.recv(buf).map_err(net)
    }

    fn write(&mut self, data: &[u8]) -> Result<()> {
        self.0.send_all(data).map_err(net)
    }

    fn secure(self: Box<Self>, host: &str) -> Result<Box<dyn Stream>> {
        let config = tls_config().map_err(unsafe_link)?;
        Ok(Box::new(Secure(TlsStream::connect(&config, host, self.0).map_err(unsafe_link)?)))
    }
}

impl Stream for Secure {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        self.0.read(buf).map_err(unsafe_link)
    }

    fn write(&mut self, data: &[u8]) -> Result<()> {
        self.0.write_all(data).map_err(unsafe_link)
    }

    fn secure(self: Box<Self>, _: &str) -> Result<Box<dyn Stream>> {
        Ok(self)
    }
}

pub fn dial(s: &Server) -> Result<Box<dyn Stream>> {
    let address = resolve_any(&s.host).map_err(net)?;
    let plain = Box::new(Plain(TcpStream::connect_addr(address, s.port).map_err(net)?));
    if s.safety == Safety::Tls { plain.secure(&s.host) } else { Ok(plain) }
}

/// Reads line by line.
pub struct Lines {
    stream: Box<dyn Stream>,
    have: Vec<u8>,
    at: usize,
}

const TOO_LONG: Trouble = Trouble::Odd("too long");

impl Lines {
    pub fn new(stream: Box<dyn Stream>) -> Self {
        Self { stream, have: Vec::new(), at: 0 }
    }

    fn more(&mut self) -> Result<()> {
        self.have.drain(..std::mem::take(&mut self.at));
        let old = self.have.len();
        self.have.resize(old + 16 * 1024, 0);
        let n = self.stream.read(&mut self.have[old..]).inspect_err(|_| self.have.truncate(old))?;
        self.have.truncate(old + n);
        if n == 0 { Err(Trouble::Offline(tr("the server has hung up").into())) } else { Ok(()) }
    }

    /// Adds a line with its end to `out`.
    pub fn line(&mut self, out: &mut Vec<u8>, most: usize) -> Result<()> {
        let mut seen = 0;
        loop {
            let rest = &self.have[self.at..];
            if let Some(n) = rest[seen..].iter().position(|b| *b == b'\n') {
                let end = seen + n + 1;
                if out.len() + end > most {
                    return Err(TOO_LONG);
                }
                out.extend(&rest[..end]);
                self.at += end;
                return Ok(());
            }
            seen = rest.len();
            if out.len() + seen > most {
                return Err(TOO_LONG);
            }
            self.more()?;
        }
    }

    /// Adds so many bytes to `out`.
    pub fn bytes(&mut self, out: &mut Vec<u8>, count: usize, most: usize) -> Result<()> {
        if out.len().saturating_add(count) > most {
            return Err(TOO_LONG);
        }
        let mut left = count;
        while left > 0 {
            if self.at == self.have.len() {
                self.more()?;
            }
            let n = left.min(self.have.len() - self.at);
            out.extend(&self.have[self.at..self.at + n]);
            self.at += n;
            left -= n;
        }
        Ok(())
    }

    pub fn send(&mut self, data: &[u8]) -> Result<()> {
        self.stream.write(data)
    }

    pub fn secure(self, host: &str) -> Result<Self> {
        // Whoever sits on the line could have said something before that would count as said by the
        // server afterwards.
        if self.at < self.have.len() {
            return Err(Trouble::Odd("words before the encryption"));
        }
        Ok(Self::new(self.stream.secure(host)?))
    }
}
