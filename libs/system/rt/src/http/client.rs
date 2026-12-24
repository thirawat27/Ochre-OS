//! Requests with connections that are used again, redirects, cookies and a cache.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;

use super::cache::{Cache, Entry};
use super::cookie::{Initiator, Jar};
use super::url::Url;
use super::wire::{Conn, Ochre, Reader, Secrecy, System, content_length, keep_alive_secs};
use super::{Error, MAX_BODY, Response, decode, headers, user_agent};
use crate::net::Identity;
use crate::sync::Mutex;

/// Redirects followed before giving up (as many as other browsers).
const MAX_REDIRECTS: usize = 20;
/// Connections to one server at a time, and idle ones kept in all.
const PER_HOST: usize = 6;
const MAX_IDLE: usize = 16;
/// How long an idle connection is kept if the server does not say.
const IDLE_MS: u64 = 30_000;
/// Time for the head of an answer, and for all of it.
const HEAD_MS: u64 = 60_000;
const WHOLE_MS: u64 = 300_000;
/// A redirect with a longer text costs its connection, not our time.
const MAX_REDIRECT_BODY: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Method {
    #[default]
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
    Options,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Head => "HEAD",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Patch => "PATCH",
            Method::Delete => "DELETE",
            Method::Options => "OPTIONS",
        }
    }

    /// Asking twice does no harm.
    pub(super) fn is_safe(self) -> bool {
        matches!(self, Method::Get | Method::Head | Method::Options)
    }
}

/// How the cache is used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CacheMode {
    #[default]
    Normal,
    /// Ask the server whether what is there is still good (Reload).
    Check,
    /// Neither read nor written.
    Off,
}

/// A request. Make one with [`Request::get`] or [`Request::post`] and change what is to be different.
#[derive(Clone, Debug)]
pub struct Request {
    pub method: Method,
    pub url: String,
    /// Further headers. Those that belong to the connection (`Host`, `Content-Length` and so on)
    /// are left out, and so is `Cookie` for a client that has cookies itself.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub initiator: Initiator,
    pub cache: CacheMode,
    /// Follow redirects.
    pub follow: bool,
    /// Largest body, before and after it is unpacked.
    pub limit: usize,
    /// How careful to be with `https`. Other than usual, the cache is left out.
    pub secrecy: Secrecy,
}

impl Request {
    pub fn get(url: &str) -> Request {
        Request {
            method: Method::Get,
            url: url.into(),
            headers: Vec::new(),
            body: Vec::new(),
            initiator: Initiator::User,
            cache: CacheMode::Normal,
            follow: true,
            limit: MAX_BODY,
            secrecy: Secrecy::default(),
        }
    }

    /// For bodies of forms see [`super::form`].
    pub fn post(url: &str, content_type: &str, body: Vec<u8>) -> Request {
        Request { method: Method::Post, body, ..Request::get(url) }.header("Content-Type", content_type)
    }

    pub fn header(mut self, name: &str, value: &str) -> Request {
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn by(mut self, initiator: Initiator) -> Request {
        self.initiator = initiator;
        self
    }

    /// Shows this certificate to the server of the address if it asks for one, and to no other: not
    /// to one that it redirects to, either.
    pub fn identity(mut self, identity: Arc<Identity>) -> Request {
        self.secrecy.identity = Some(identity);
        self
    }

    /// Asks the authority of the server's certificate whether it is revoked, before the request goes
    /// out ([`tls::Config::check_revocation`]). It learns that someone here visits one of many hosts.
    pub fn check_revoked(mut self) -> Request {
        self.secrecy.check_revoked = true;
        self
    }
}

type Key = (bool, String, u16, (u64, bool));

#[derive(Default)]
struct Pool {
    /// Connections that wait, and until when.
    idle: Vec<(Key, u64, Conn)>,
    busy: Vec<Key>,
}

/// A place among the connections to a server, given back when dropped.
struct Slot<'a> {
    client: &'a Client,
    key: Key,
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        let mut p = self.client.pool.lock();
        if let Some(i) = p.busy.iter().position(|k| *k == self.key) {
            p.busy.swap_remove(i);
        }
    }
}

/// Takes the parts of a file and its whole size where that is known; returns whether to go on.
type Take<'a> = &'a mut dyn FnMut(&[u8], Option<u64>) -> bool;

/// Sends requests. Several threads can share one.
pub struct Client {
    sys: Box<dyn System>,
    jar: Option<Mutex<Jar>>,
    cache: Option<Mutex<Cache>>,
    pool: Mutex<Pool>,
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

impl Client {
    /// Without cookies and without a cache.
    pub fn new() -> Client {
        Client::with_system(Box::new(Ochre))
    }

    /// With another way to connect, for tests.
    pub fn with_system(sys: Box<dyn System>) -> Client {
        Client { sys, jar: None, cache: None, pool: Mutex::new(Pool::default()) }
    }

    pub fn with_cookies(mut self, jar: Jar) -> Client {
        self.jar = Some(Mutex::new(jar));
        self
    }

    /// With a cache in memory and, if `dir` is given, in this folder, which must be its own.
    pub fn with_cache(mut self, dir: Option<&str>) -> Client {
        self.cache = Some(Mutex::new(Cache::new(dir)));
        self
    }

    /// Works with the cookies, if the client has some.
    pub fn cookies<T>(&self, f: impl FnOnce(&mut Jar) -> T) -> Option<T> {
        self.jar.as_ref().map(|j| f(&mut j.lock()))
    }

    pub fn clear_cache(&self) {
        if let Some(c) = &self.cache {
            c.lock().clear();
        }
    }

    /// Sends a request and reads the answer. Any status is an answer: see [`Response::status`].
    pub fn send(&self, req: &Request) -> Result<Response, Error> {
        self.run(req, None)
    }

    /// Like [`Client::send`], but the body of a 200 goes to `take` in parts, as the server sends
    /// it, without the cache and without a limit for the time.
    pub fn stream(&self, req: &Request, take: Take) -> Result<Response, Error> {
        self.run(req, Some(take))
    }

    fn run(&self, req: &Request, mut take: Option<Take>) -> Result<Response, Error> {
        let token = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
        if !req.headers.iter().all(|(k, v)| token(k) && !v.bytes().any(|b| b != b'\t' && b.is_ascii_control())) {
            return Err(Error::BadRequest("a header that is not allowed"));
        }
        let mut req = req.clone();
        let mut url = Url::parse(&req.url).ok_or(Error::BadUrl)?;
        if req.secrecy.identity.is_some() && !url.https {
            return Err(Error::BadRequest("a client certificate needs https"));
        }
        for _ in 0..=MAX_REDIRECTS {
            let next = |r: &Response| {
                let moved = req.follow && matches!(r.status, 301 | 302 | 303 | 307 | 308);
                r.header("location").filter(|_| moved).and_then(|l| url.join(l))
            };
            let r = self.once(&req, &url, &next, &mut take)?;
            let Some(to) = next(&r) else { return Ok(r) };
            if url.https && !to.https {
                return Err(Error::BadResponse("a redirect to an address without encryption"));
            }
            // As browsers do it: only 307 and 308 send a form again.
            let again = match r.status {
                301 | 302 => req.method != Method::Post,
                303 => matches!(req.method, Method::Get | Method::Head),
                _ => true,
            };
            if !again {
                req.method = Method::Get;
                req.body.clear();
                req.headers.retain(|(k, _)| !k.to_ascii_lowercase().starts_with("content-"));
            }
            if !to.same_origin(&url) {
                req.secrecy.identity = None;
                req.headers.retain(|(k, _)| !["authorization", "cookie", "proxy-authorization"].contains(&k.to_ascii_lowercase().as_str()));
            }
            url = to;
        }
        Err(Error::TooManyRedirects)
    }

    /// The headers for a request, without those of the connection.
    fn headers(&self, req: &Request, url: &Url, whole: bool) -> Vec<(String, String)> {
        const OURS: [&str; 11] = [
            "host",
            "content-length",
            "transfer-encoding",
            "connection",
            "keep-alive",
            "te",
            "trailer",
            "upgrade",
            "expect",
            "accept-encoding",
            "proxy-connection",
        ];
        let mut out: Vec<(String, String)> = Vec::new();
        for (k, v) in &req.headers {
            let low = k.to_ascii_lowercase();
            if !OURS.contains(&low.as_str()) && !(low == "cookie" && self.jar.is_some()) {
                out.push((k.clone(), v.clone()));
            }
        }
        let mut add = |k: &str, v: &str| {
            if !v.is_empty() && !out.iter().any(|h| h.0.eq_ignore_ascii_case(k)) {
                out.push((k.into(), v.into()));
            }
        };
        add("User-Agent", &user_agent());
        add("Accept", "*/*");
        let thai = crate::config_get(abi::config::LANGUAGE) == 1;
        add("Accept-Language", if thai { "th-TH,th;q=0.9,en;q=0.8" } else { "en-US,en;q=0.9" });
        // Brotli only where nobody on the way can stumble over it, as other browsers do.
        add("Accept-Encoding", if whole { "identity" } else { ["gzip, deflate", "gzip, deflate, br"][usize::from(url.https)] });
        if let Some(page) = req.initiator.page() {
            let secret = page.https && !url.https;
            // Other sites learn only where a visitor comes from, not from which page.
            let from = if page.same_origin(url) { page.to_string() } else { page.origin() + "/" };
            add("Referer", if secret { "" } else { &from });
            if !req.method.is_safe() {
                add("Origin", if secret { "null" } else { &from[..page.origin().len()] });
            }
        }
        if let Some(j) = &self.jar {
            add("Cookie", &j.lock().header(url, &req.initiator, req.method, self.sys.unix_time()));
        }
        out
    }

    /// One request, answered by the cache or the server. The text of a redirect, for which `next`
    /// gives an address, is not kept.
    fn once(&self, req: &Request, url: &Url, next: &dyn Fn(&Response) -> Option<Url>, take: &mut Option<Take>) -> Result<Response, Error> {
        let mut sent = self.headers(req, url, take.is_some());
        let special = |k: &str| k.eq_ignore_ascii_case("range") || k.eq_ignore_ascii_case("authorization") || k.to_ascii_lowercase().starts_with("if-");
        let cacheable =
            req.method == Method::Get && req.body.is_empty() && req.cache != CacheMode::Off && take.is_none() && !sent.iter().any(|h| special(&h.0));
        let cacheable = cacheable && req.secrecy.key() == (0, false);
        let cache = self.cache.as_ref().filter(|_| cacheable);
        let (key, now) = (url.to_string(), self.sys.unix_time());
        let old = cache.and_then(|c| c.lock().find(&key, now)).filter(|e| e.fits(&sent));
        if let Some(e) = &old {
            if req.cache == CacheMode::Normal && e.is_fresh(now) && e.body.len() <= req.limit {
                return Ok(answer(e));
            }
            sent.extend(e.questions());
        }
        if req.cache == CacheMode::Check {
            // For the caches on the way.
            sent.push(("Cache-Control".into(), "max-age=0".into()));
        }

        let (mut reader, status, head, slot) = self.exchange(req, url, &sent)?;
        let secure = reader.conn.secure;
        let now = self.sys.unix_time();
        if let Some(j) = &self.jar {
            let mut j = j.lock();
            headers(&head, "set-cookie").for_each(|line| j.set(line, url, &req.initiator, now));
        }
        let mut r = Response { url: key, status, head, body: Vec::new(), secure, from_cache: false };
        let moved = next(&r).is_some();
        // The head alone answers these.
        let framing = if req.method == Method::Head { 204 } else { status };
        let body = match take {
            Some(take) if status == 200 && !moved => {
                let size = content_length(&r.head)?.map(|n| n as u64);
                reader.until = u64::MAX;
                reader.body(framing, &r.head, req.limit, &mut |part| take(part, size))
            }
            // Its caller only wants to know the status.
            Some(_) if !moved => Ok(false),
            _ => {
                let limit = if moved { MAX_REDIRECT_BODY } else { req.limit };
                reader.until = self.sys.uptime_ms().saturating_add(WHOLE_MS);
                let all = &mut r.body;
                reader.body(framing, &r.head, limit, &mut |part| {
                    all.extend_from_slice(part);
                    true
                })
            }
        };
        match body {
            Ok(true) => self.put_back(&slot.key, reader.conn, &r.head),
            Ok(false) => {}
            Err(_) if moved => {}
            Err(e) => return Err(e),
        }
        drop(slot);

        if let (304, Some(e), Some(c)) = (status, &old, cache) {
            let mut e = Entry::clone(e);
            e.renew(&r.head, now);
            let r = answer(&e);
            c.lock().keep(e, now);
            return if r.body.len() <= req.limit { Ok(r) } else { Err(Error::TooLarge) };
        }
        if moved {
            r.body.clear();
        } else {
            let names: Vec<&str> = headers(&r.head, "content-encoding").collect();
            r.body = decode::decode(&names.join(","), core::mem::take(&mut r.body), req.limit)?;
        }
        if let Some(c) = cache {
            match Entry::new(r.url.clone(), status, &r.head, &r.body, secure, now, &sent) {
                Some(e) => c.lock().keep(e, now),
                // What was there is out of date, unless the server only had a bad moment.
                None if status < 500 && old.is_some() => c.lock().forget(&r.url),
                None => {}
            }
        } else if let Some(c) = &self.cache
            && !req.method.is_safe()
            && status < 400
        {
            c.lock().forget(&r.url);
        }
        Ok(r)
    }

    /// Sends the request on an idle connection or a new one, and reads the head of the answer.
    fn exchange(&self, req: &Request, url: &Url, sent: &[(String, String)]) -> Result<(Reader<'_>, u32, String, Slot<'_>), Error> {
        let mut text = format!("{} {} HTTP/1.1\r\nHost: {}\r\n", req.method.as_str(), url.path, url.authority());
        for (k, v) in sent {
            text.push_str(&format!("{k}: {v}\r\n"));
        }
        if !req.body.is_empty() || matches!(req.method, Method::Post | Method::Put | Method::Patch) {
            text.push_str(&format!("Content-Length: {}\r\n", req.body.len()));
        }
        text.push_str("\r\n");
        let slot = self.slot((url.https, url.host.clone(), url.port, req.secrecy.key()))?;
        // The server may close an idle connection just when it is used. Then a request that only
        // asks is sent again, and the others never go on such a connection.
        let mut old = if req.method.is_safe() { self.idle(&slot.key) } else { None };
        loop {
            let conn = match old.take() {
                Some(c) => c,
                None => Conn::new(self.sys.connect(url, &req.secrecy)?),
            };
            let until = self.sys.uptime_ms().saturating_add(HEAD_MS);
            let mut reader = Reader { conn, sys: &*self.sys, until };
            let link = &mut reader.conn.link;
            let written = link.write_all(text.as_bytes()).and_then(|()| if req.body.is_empty() { Ok(()) } else { link.write_all(&req.body) });
            // A server may refuse a large body before it has all of it, and say why.
            let r = if written.is_err() && req.body.is_empty() { Err(Error::Net(0)) } else { reader.head() };
            match (r, written) {
                (Ok((status, head)), _) => return Ok((reader, status, head, slot)),
                (Err(e), _) if matches!(e, Error::Net(c) if c == -abi::err::ETIMEDOUT) => return Err(e),
                (Err(_), _) if reader.conn.reused && !reader.conn.answered => {}
                (Err(_), Err(e)) | (Err(e), _) => return Err(e),
            }
        }
    }

    /// Waits for a place among the connections to a server.
    fn slot(&self, key: Key) -> Result<Slot<'_>, Error> {
        let until = self.sys.uptime_ms().saturating_add(HEAD_MS);
        loop {
            {
                let mut p = self.pool.lock();
                if p.busy.iter().filter(|k| **k == key).count() < PER_HOST {
                    p.busy.push(key.clone());
                    return Ok(Slot { client: self, key });
                }
            }
            if self.sys.uptime_ms() >= until {
                return Err(Error::Net(-abi::err::ETIMEDOUT));
            }
            self.sys.sleep_ms(10);
        }
    }

    fn idle(&self, key: &Key) -> Option<Conn> {
        let now = self.sys.uptime_ms();
        loop {
            let (gone, found) = {
                let mut p = self.pool.lock();
                let (keep, gone) = core::mem::take(&mut p.idle).into_iter().partition::<Vec<_>, _>(|i| i.1 > now);
                p.idle = keep;
                // The one used last is the least likely to be closed.
                let i = p.idle.iter().rposition(|i| i.0 == *key);
                (gone, i.map(|i| p.idle.remove(i).2))
            };
            // Closing says goodbye to the server: not while others wait for the list.
            drop(gone);
            let mut c = found?;
            if c.link.is_quiet() {
                (c.reused, c.answered) = (true, false);
                return Some(c);
            }
        }
    }

    fn put_back(&self, key: &Key, conn: Conn, head: &str) {
        let ms = keep_alive_secs(head).map_or(IDLE_MS, |s| s.saturating_sub(1).saturating_mul(1000).min(IDLE_MS));
        if !conn.is_clean() || ms == 0 {
            return;
        }
        let until = self.sys.uptime_ms().saturating_add(ms);
        let mut p = self.pool.lock();
        p.idle.push((key.clone(), until, conn));
        let extra = (p.idle.len() > MAX_IDLE).then(|| p.idle.remove(0));
        drop(p);
        drop(extra);
    }
}

fn answer(e: &Entry) -> Response {
    Response { url: e.url.clone(), status: e.status, head: e.head.clone(), body: e.body.clone(), secure: e.secure, from_cache: true }
}

/// The client of [`super::get`] and [`super::download`]: a program that loads many files from one
/// server needs only one handshake.
pub fn shared() -> Arc<Client> {
    static SHARED: Mutex<Option<Arc<Client>>> = Mutex::new(None);
    SHARED.lock().get_or_insert_with(Arc::default).clone()
}
