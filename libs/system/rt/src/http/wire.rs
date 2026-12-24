//! HTTP/1.1 on a connection: heads, and bodies of known length, in chunks or up to the end.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

use super::{Client, Error, Request, header, headers};
use crate::net::{self, SessionInfo, TcpStream, TlsStream};
use crate::sync::Mutex;

/// Largest response header block accepted.
const MAX_HEAD: usize = 64 * 1024;
/// `1xx` answers before the real one.
const MAX_INTERIM: usize = 8;
/// More than one TLS record holds, see [`Conn::is_clean`].
const BUFFER: usize = 32 * 1024;

/// A connection to a server.
pub trait Link: Send {
    fn write_all(&mut self, data: &[u8]) -> Result<(), Error>;
    /// Reads some bytes; 0 at the end.
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error>;
    /// Whether nothing has come in: a server that has something to say between two requests closes.
    fn is_quiet(&self) -> bool;
}

/// What a request wants of its encrypted connection beyond the usual.
#[derive(Clone, Debug, Default)]
pub struct Secrecy {
    /// Who asks, if the server wants to know.
    pub identity: Option<Arc<net::Identity>>,
    /// Ask the authority whether it has revoked the certificate, and give up if there is no telling.
    pub check_revoked: bool,
}

impl Secrecy {
    /// Requests with different ones never share a connection.
    pub(super) fn key(&self) -> (u64, bool) {
        (self.identity.as_ref().map_or(0, |i| i.id), self.check_revoked)
    }
}

/// What a client needs from the system. Tests bring their own.
pub trait System: Send + Sync {
    /// Connects to the server of `url`: verified TLS for https, and then what it agreed on.
    fn connect(&self, url: &super::Url, secrecy: &Secrecy) -> Result<(Box<dyn Link>, Option<SessionInfo>), Error>;
    /// Milliseconds that only go forward.
    fn uptime_ms(&self) -> u64;
    /// Seconds since 1970.
    fn unix_time(&self) -> u64;
    fn sleep_ms(&self, ms: u64);
}

/// Ochre itself.
pub(super) struct Ochre;

struct Plain(TcpStream);

struct Secure {
    tls: TlsStream,
    /// Its socket, which the stream keeps open.
    fd: usize,
}

/// TLS errors that are errors of the network below.
fn tls_error(e: tls::Error) -> Error {
    if let tls::Error::Io(code) = e { Error::Net(code) } else { Error::Tls(e) }
}

fn quiet(fd: usize) -> bool {
    let mut p = [abi::PollFd { fd: fd as i32, events: abi::poll::IN, revents: 0 }];
    crate::fs::poll(&mut p, Some(0)) == Ok(0)
}

impl Link for Plain {
    fn write_all(&mut self, data: &[u8]) -> Result<(), Error> {
        self.0.send_all(data).map_err(Error::Net)
    }
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        self.0.recv(buf).map_err(Error::Net)
    }
    fn is_quiet(&self) -> bool {
        quiet(self.0.fd())
    }
}

impl Link for Secure {
    fn write_all(&mut self, data: &[u8]) -> Result<(), Error> {
        self.tls.write_all(data).map_err(tls_error)
    }
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        self.tls.read(buf).map_err(tls_error)
    }
    fn is_quiet(&self) -> bool {
        quiet(self.fd)
    }
}

impl Drop for Secure {
    fn drop(&mut self) {
        self.tls.close();
    }
}

/// A list of revoked certificates. What was fetched is used for as long as its server says.
fn fetch_list(url: &str) -> Option<Vec<u8>> {
    static LISTS: Mutex<Option<Arc<Client>>> = Mutex::new(None);
    let client = LISTS.lock().get_or_insert_with(|| Arc::new(Client::new().with_cache(None))).clone();
    client.send(&Request::get(url)).ok().filter(|r| r.status == 200).map(|r| r.body)
}

impl System for Ochre {
    fn connect(&self, url: &super::Url, secrecy: &Secrecy) -> Result<(Box<dyn Link>, Option<SessionInfo>), Error> {
        // A request made right after boot should not fail just because DHCP is still running.
        net::wait_for_address(15_000);
        let ip = net::resolve_any(&url.host).map_err(|e| {
            // The kernel says so when no server knows the name. A connection can fail that way, too.
            Error::Net(if e == -abi::err::EHOSTUNREACH { -abi::err::ENOENT } else { e })
        })?;
        let tcp = TcpStream::connect_addr(ip, url.port).map_err(Error::Net)?;
        if !url.https {
            return Ok((Box::new(Plain(tcp)), None));
        }
        let fd = tcp.fd();
        let config = secrecy.identity.as_ref().map_or_else(net::tls_config, |i| Ok(i.config.clone())).map_err(Error::Tls)?;
        let tls = TlsStream::connect(&config, &url.host, tcp).map_err(tls_error)?;
        if secrecy.check_revoked {
            config.check_revocation(&url.host, tls.peer_certificates(), &mut fetch_list).map_err(Error::Tls)?;
        }
        let info = tls.info();
        Ok((Box::new(Secure { tls, fd }), Some(info)))
    }
    fn uptime_ms(&self) -> u64 {
        crate::time::uptime_ms()
    }
    fn unix_time(&self) -> u64 {
        crate::time::now_ms() / 1000
    }
    fn sleep_ms(&self, ms: u64) {
        crate::time::sleep_ms(ms);
    }
}

/// Takes a part of a body, and returns whether to go on.
pub(super) type Sink<'a> = &'a mut dyn FnMut(&[u8]) -> bool;

/// A connection and what was read from it (`buf[pos..len]` is still to be used).
pub(super) struct Conn {
    pub link: Box<dyn Link>,
    pub secure: Option<SessionInfo>,
    buf: Vec<u8>,
    pos: usize,
    len: usize,
    /// The last read filled all the room it had.
    full: bool,
    /// Something of the present answer has come.
    pub answered: bool,
    /// Used for a request before.
    pub reused: bool,
}

/// Reads from a connection until a time (of [`System::uptime_ms`]).
pub(super) struct Reader<'a> {
    pub conn: Conn,
    pub sys: &'a dyn System,
    pub until: u64,
}

impl Conn {
    pub fn new((link, secure): (Box<dyn Link>, Option<SessionInfo>)) -> Conn {
        Conn { link, secure, buf: vec![0; BUFFER], pos: 0, len: 0, full: false, answered: false, reused: false }
    }

    /// Nothing is left of the answer: not here, and not in the TLS stream, which would have
    /// filled the buffer. What is left would pass for the answer to the next request.
    pub fn is_clean(&self) -> bool {
        self.pos == self.len && !self.full
    }
}

impl Reader<'_> {
    /// Read more bytes into the buffer; false at the end of the stream.
    fn fill(&mut self) -> Result<bool, Error> {
        // A server that sends one byte at a time must not hold the caller for ever.
        if self.sys.uptime_ms() >= self.until {
            return Err(Error::Net(-abi::err::ETIMEDOUT));
        }
        let c = &mut self.conn;
        if c.pos == c.len {
            (c.pos, c.len) = (0, 0);
        } else if c.len == c.buf.len() {
            c.buf.copy_within(c.pos..c.len, 0);
            (c.pos, c.len) = (0, c.len - c.pos);
        }
        let room = &mut c.buf[c.len..];
        let size = room.len();
        let n = c.link.read(room)?;
        c.full = n == size;
        c.len += n;
        c.answered |= n > 0;
        Ok(n > 0)
    }

    /// One line without its CRLF (or LF); `None` at the end of the stream.
    fn line(&mut self, limit: usize) -> Result<Option<String>, Error> {
        let mut out = Vec::new();
        loop {
            let c = &mut self.conn;
            let new = &c.buf[c.pos..c.len];
            let end = new.iter().position(|&b| b == b'\n');
            out.extend_from_slice(&new[..end.unwrap_or(new.len())]);
            c.pos = end.map_or(c.len, |i| c.pos + i + 1);
            if out.len() > limit {
                return Err(Error::BadResponse("header line too long"));
            }
            if end.is_some() {
                if out.last() == Some(&b'\r') {
                    out.pop();
                }
                return Ok(Some(String::from_utf8_lossy(&out).into_owned()));
            }
            if !self.fill()? {
                return Ok((!out.is_empty()).then(|| String::from_utf8_lossy(&out).into_owned()));
            }
        }
    }

    /// Give up to `n` bytes to `out`; returns how many there were (less at end of stream).
    fn take(&mut self, mut n: usize, out: Sink) -> Result<usize, Error> {
        let mut got = 0;
        while n > 0 {
            if self.conn.pos == self.conn.len && !self.fill()? {
                break;
            }
            let c = &mut self.conn;
            let k = n.min(c.len - c.pos);
            if !out(&c.buf[c.pos..c.pos + k]) {
                return Err(Error::Net(-abi::err::EINTR));
            }
            c.pos += k;
            n -= k;
            got += k;
        }
        Ok(got)
    }

    /// Read the status line and headers (skipping `100 Continue` responses).
    pub fn head(&mut self) -> Result<(u32, String), Error> {
        for _ in 0..=MAX_INTERIM {
            let line = self.line(MAX_HEAD)?.ok_or(Error::BadResponse("connection closed before a response"))?;
            if !line.starts_with("HTTP/") {
                return Err(Error::BadResponse("not an HTTP response"));
            }
            let code = line.split_whitespace().nth(1).filter(|c| c.len() == 3).and_then(|c| number(c, 10));
            let status = code.filter(|c| *c >= 100).ok_or(Error::BadResponse("bad status line"))? as u32;
            let mut head = line + "\r\n";
            loop {
                let l = self.line(MAX_HEAD)?.ok_or(Error::BadResponse("connection closed in the headers"))?;
                if l.is_empty() {
                    break;
                }
                if l.starts_with([' ', '\t']) {
                    // An old way to go on with the header before.
                    head.truncate(head.len() - 2);
                    head.push(' ');
                }
                head.push_str(l.trim_start());
                head.push_str("\r\n");
                if head.len() > MAX_HEAD {
                    return Err(Error::BadResponse("headers too long"));
                }
            }
            if status >= 200 {
                return Ok((status, head));
            }
        }
        Err(Error::BadResponse("too many interim responses"))
    }

    /// Read the body as framed by the headers, up to `limit` bytes. Returns whether the
    /// connection can be used again.
    pub fn body(&mut self, status: u32, head: &str, limit: usize, out: Sink) -> Result<bool, Error> {
        let keep = head.starts_with("HTTP/1.1") && !headers(head, "connection").any(|v| has_word(v, "close"));
        if matches!(status, 204 | 304) {
            return Ok(keep);
        }
        let mut left = limit;
        let length = content_length(head)?;
        if let Some(coding) = headers(head, "transfer-encoding").last() {
            // Without chunks at the end, the body goes up to the end of the connection.
            if coding.rsplit(',').next().is_some_and(|c| c.trim().eq_ignore_ascii_case("chunked")) {
                self.chunks(left, out)?;
                // With a length as well, somebody on the way may see another end of the answer.
                return Ok(keep && length.is_none());
            }
        } else if let Some(n) = length {
            if n > limit {
                return Err(Error::TooLarge);
            }
            if self.take(n, out)? < n {
                return Err(Error::BadResponse("connection closed before the whole page arrived"));
            }
            return Ok(keep);
        }
        // No framing: the body ends with the connection.
        loop {
            if self.conn.pos == self.conn.len && !self.fill()? {
                return Ok(false);
            }
            let n = self.conn.len - self.conn.pos;
            if n > left {
                return Err(Error::TooLarge);
            }
            left -= n;
            self.take(n, out)?;
        }
    }

    fn chunks(&mut self, mut left: usize, out: Sink) -> Result<(), Error> {
        const CUT: Error = Error::BadResponse("connection closed in a chunked body");
        loop {
            let line = self.line(1024)?.ok_or(CUT)?;
            let n = number(line.split(';').next().unwrap_or("").trim(), 16).ok_or(Error::BadResponse("bad chunk size"))?;
            if n == 0 {
                // Trailers, up to the empty line (or the end of the stream).
                let mut room = MAX_HEAD;
                while let Some(l) = self.line(MAX_HEAD)?.filter(|l| !l.is_empty()) {
                    room = room.checked_sub(l.len() + 2).ok_or(Error::BadResponse("headers too long"))?;
                }
                return Ok(());
            }
            // `n` comes from the server: compare without adding, so a huge
            // chunk size cannot wrap around the limit.
            if n > left {
                return Err(Error::TooLarge);
            }
            left -= n;
            if self.take(n, out)? < n {
                return Err(CUT);
            }
            // The CRLF after the chunk data.
            if !self.line(2)?.ok_or(CUT)?.is_empty() {
                return Err(Error::BadResponse("bad chunk"));
            }
        }
    }
}

/// Digits only: `parse` would also take a sign.
fn number(s: &str, radix: u32) -> Option<usize> {
    s.chars().all(|c| c.is_digit(radix)).then(|| usize::from_str_radix(s, radix).ok())?
}

/// The length that the headers give; several must agree.
pub(super) fn content_length(head: &str) -> Result<Option<usize>, Error> {
    const BAD: Error = Error::BadResponse("bad Content-Length");
    let mut found = None;
    for v in headers(head, "content-length").flat_map(|v| v.split(',')) {
        let n = number(v.trim(), 10).ok_or(BAD)?;
        if found.is_some_and(|f| f != n) {
            return Err(BAD);
        }
        found = Some(n);
    }
    Ok(found)
}

/// Whether a list with commas has `word`.
pub(super) fn has_word(list: &str, word: &str) -> bool {
    list.split(',').any(|w| w.trim().eq_ignore_ascii_case(word))
}

/// How long the server keeps an idle connection, if it says so.
pub(super) fn keep_alive_secs(head: &str) -> Option<u64> {
    let v = header(head, "keep-alive")?;
    v.split(',').find_map(|p| p.trim().strip_prefix("timeout=")?.trim().parse().ok())
}
