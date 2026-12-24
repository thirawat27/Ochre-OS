//! Tests against a server in the test itself, on 127.0.0.1. Every name leads there, and `https`
//! only pretends: TLS has its own tests in `libs/net/tls`.

extern crate std;

use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use alloc::{format, vec};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

use super::cookie::{Initiator, Jar};
use super::*;

// ---- the server ----------------------------------------------------------------------

/// A request as the server saw it.
#[derive(Clone, Debug)]
struct Seen {
    method: String,
    path: String,
    head: String,
    body: Vec<u8>,
    connection: usize,
}

impl Seen {
    fn get(&self, name: &str) -> &str {
        header(&self.head, name).unwrap_or("")
    }
}

/// Bytes to answer with, and whether to go on with the connection.
type Reply = (Vec<u8>, bool);

struct Server {
    port: u16,
    seen: Arc<Mutex<Vec<Seen>>>,
}

fn ok(headers: &str, body: &[u8]) -> Reply {
    let mut r = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n{headers}\r\n", body.len()).into_bytes();
    r.extend_from_slice(body);
    (r, true)
}

fn redirect(status: u32, to: &str) -> Reply {
    (format!("HTTP/1.1 {status} Moved\r\nLocation: {to}\r\nContent-Length: 5\r\n\r\nmoved").into_bytes(), true)
}

fn read_request(s: &mut TcpStream) -> Option<(String, Vec<u8>)> {
    let (mut head, mut one) = (Vec::new(), [0]);
    while !head.ends_with(b"\r\n\r\n") {
        s.read_exact(&mut one).ok()?;
        head.push(one[0]);
    }
    let head = String::from_utf8(head).ok()?;
    let mut body = vec![0; header(&head, "content-length").map_or(0, |l| l.parse().unwrap())];
    s.read_exact(&mut body).ok()?;
    Some((head, body))
}

fn serve(answer: impl Fn(&Seen) -> Reply + Send + Sync + 'static) -> Server {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let (port, seen) = (l.local_addr().unwrap().port(), Arc::new(Mutex::new(Vec::new())));
    let (log, answer) = (seen.clone(), Arc::new(answer));
    std::thread::spawn(move || {
        for (connection, s) in l.incoming().enumerate() {
            let (Ok(mut s), log, answer) = (s, log.clone(), answer.clone()) else { return };
            std::thread::spawn(move || {
                while let Some((head, body)) = read_request(&mut s) {
                    let mut line = head.split(' ');
                    let (method, path) = (line.next().unwrap().to_owned(), line.next().unwrap().to_owned());
                    let r = Seen { method, path, head: head.clone(), body, connection };
                    log.lock().unwrap().push(r.clone());
                    let (data, go_on) = answer(&r);
                    if s.write_all(&data).is_err() || !go_on {
                        return;
                    }
                }
            });
        }
    });
    Server { port, seen }
}

// ---- the system ----------------------------------------------------------------------

struct Tcp(TcpStream);

fn net(e: std::io::Error) -> Error {
    Error::Net(-match e.kind() {
        ErrorKind::TimedOut | ErrorKind::WouldBlock => abi::err::ETIMEDOUT,
        ErrorKind::ConnectionRefused => abi::err::ECONNREFUSED,
        _ => abi::err::EPIPE,
    })
}

impl Link for Tcp {
    fn write_all(&mut self, data: &[u8]) -> Result<(), Error> {
        self.0.write_all(data).map_err(net)
    }
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        self.0.read(buf).map_err(net)
    }
    fn is_quiet(&self) -> bool {
        self.0.set_nonblocking(true).unwrap();
        let r = self.0.peek(&mut [0]);
        self.0.set_nonblocking(false).unwrap();
        r.is_err_and(|e| e.kind() == ErrorKind::WouldBlock)
    }
}

/// To which host, and with which secrecy.
type Wanted = (String, (u64, bool));

struct Fake {
    port: u16,
    start: Instant,
    /// Milliseconds added to the clocks.
    later: Arc<AtomicU64>,
    connected: Arc<AtomicUsize>,
    /// Of every connection.
    secrecy: Arc<Mutex<Vec<Wanted>>>,
}

const NOW: u64 = 1_800_000_000;

impl System for Fake {
    fn connect(&self, url: &Url, secrecy: &Secrecy) -> Result<(Box<dyn Link>, Option<SessionInfo>), Error> {
        self.connected.fetch_add(1, SeqCst);
        self.secrecy.lock().unwrap().push((url.host.clone(), secrecy.key()));
        let s = TcpStream::connect(("127.0.0.1", self.port)).map_err(net)?;
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        Ok((Box::new(Tcp(s)), url.https.then_some(SessionInfo { version: "TLS 1.3", suite: "TLS13_AES_128_GCM_SHA256", resumed: false })))
    }
    fn uptime_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64 + self.later.load(SeqCst)
    }
    fn unix_time(&self) -> u64 {
        NOW + self.later.load(SeqCst) / 1000
    }
    fn sleep_ms(&self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
}

struct Web {
    server: Server,
    client: Client,
    later: Arc<AtomicU64>,
    connected: Arc<AtomicUsize>,
    secrecy: Arc<Mutex<Vec<Wanted>>>,
}

impl Web {
    fn new(answer: impl Fn(&Seen) -> Reply + Send + Sync + 'static) -> Web {
        Web::with(answer, |c| c)
    }
    fn with(answer: impl Fn(&Seen) -> Reply + Send + Sync + 'static, more: impl FnOnce(Client) -> Client) -> Web {
        let (server, later, connected) = (serve(answer), Arc::new(AtomicU64::new(0)), Arc::new(AtomicUsize::new(0)));
        let fake = Fake { port: server.port, start: Instant::now(), later: later.clone(), connected: connected.clone(), secrecy: Arc::default() };
        let secrecy = fake.secrecy.clone();
        Web { server, client: more(Client::with_system(Box::new(fake))), later, connected, secrecy }
    }
    fn get(&self, url: &str) -> Result<Response, Error> {
        self.client.send(&Request::get(url))
    }
    fn seen(&self) -> Vec<Seen> {
        self.server.seen.lock().unwrap().clone()
    }
    fn connections(&self) -> usize {
        self.connected.load(SeqCst)
    }
    fn wait(&self, secs: u64) {
        self.later.fetch_add(secs * 1000, SeqCst);
    }
}

/// What a client makes of these bytes, after which the server closes.
fn raw(bytes: &[u8]) -> Result<Response, Error> {
    let b = bytes.to_vec();
    Web::new(move |_| (b.clone(), false)).get("http://a.test/")
}

fn u(s: &str) -> Url {
    Url::parse(s).unwrap()
}

// ---- addresses -----------------------------------------------------------------------

#[test]
fn addresses_are_taken_apart() {
    let a = u("HTTPS://user:pw@Example.COM:8443/a b?q=\u{e01}#top");
    assert_eq!((a.https, a.host.as_str(), a.port, a.path.as_str()), (true, "example.com", 8443, "/a%20b?q=%E0%B8%81"));
    assert_eq!(u("example.com").to_string(), "http://example.com/");
    assert_eq!(u("example.com?u=http://x/").path, "/?u=http://x/");
    assert_eq!(u("http://[::1]:81/").authority(), "[::1]:81");
    // As browsers read it, not as the address of the second name.
    assert_eq!(u("http://good.test\\@evil.test/").host, "good.test");
    assert_eq!(u("http://a/x\r\nInjected: 1").path, "/xInjected:%201");
    for bad in ["ftp://a/", "http://", "http://a b/", "http://a:99999/", "", "http://[::1", "javascript:alert(1)"] {
        assert_eq!(Url::parse(bad), None, "{bad}");
    }
}

#[test]
fn links_are_resolved() {
    let base = u("https://a.test/dir/page?x=1");
    for (href, want) in [
        ("b", "https://a.test/dir/b"),
        ("../b", "https://a.test/b"),
        ("../../../b/./c/..", "https://a.test/b/"),
        ("%2e%2e/b", "https://a.test/b"),
        ("/b?next=http://c.test/../d", "https://a.test/b?next=http://c.test/../d"),
        ("b?u=c://d", "https://a.test/dir/b?u=c://d"),
        ("?y=2", "https://a.test/dir/page?y=2"),
        ("#there", "https://a.test/dir/page?x=1"),
        ("", "https://a.test/dir/page?x=1"),
        ("//b.test/c", "https://b.test/c"),
        ("http://b.test", "http://b.test/"),
    ] {
        assert_eq!(base.join(href).map(|u| u.to_string()).as_deref(), Some(want), "{href}");
    }
    for other in ["javascript:alert(1)", "mailto:a@b.test", "data:text/html,x", "file:///home/x", "about:blank"] {
        assert_eq!(base.join(other), None, "{other}");
    }
}

#[test]
fn sites_end_below_public_suffixes() {
    for (host, want) in [
        ("www.example.com", "example.com"),
        ("a.b.example.co.th", "example.co.th"),
        ("example.co.th", "example.co.th"),
        ("co.th", "co.th"),
        ("www.bbc.co.uk", "bbc.co.uk"),
        ("me.github.io", "me.github.io"),
        ("x.me.github.io", "me.github.io"),
        ("127.0.0.1", "127.0.0.1"),
        ("localhost", "localhost"),
        ("a..com", ".com"),
    ] {
        assert_eq!(url::site(host), want, "{host}");
    }
}

// ---- bodies --------------------------------------------------------------------------

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

fn gzip(data: &[u8]) -> Vec<u8> {
    // With a name and an extra field, which must be skipped.
    let mut z = vec![0x1f, 0x8b, 8, 4 | 8, 0, 0, 0, 0, 0, 3, 2, 0, 7, 7, b'n', 0];
    z.extend(miniz_oxide::deflate::compress_to_vec(data, 6));
    z.extend(decode::crc32(data).to_le_bytes());
    z.extend((data.len() as u32).to_le_bytes());
    z
}

/// `ochre brotli สวัสดี ` twenty times.
const BROTLI: &str = "1b7f02f81d89e9c638590c8ec96b0d0ef226166487c777248a88aebbe38fbe8e5881d04587f182355cacd42a87c3627058343e";
/// 32 MiB of zeros.
const BROTLI_BOMB: &str = "cbffff3ff82700e2b14020f7fe8fffff7ff04f00c4611180eefd1fffffffe09f0088c30200ddfbbffcffffc33f0110870500baf77f";

fn encoded(coding: &str, body: Vec<u8>) -> Result<Vec<u8>, Error> {
    let h = format!("Content-Encoding: {coding}\r\n");
    Web::new(move |_| ok(&h, &body)).get("https://a.test/").map(|r| r.body)
}

#[test]
fn bodies_are_unpacked() {
    let text = "สวัสดี hello ".repeat(5000).into_bytes();
    let zlib = miniz_oxide::deflate::compress_to_vec_zlib(&text, 6);
    let bare = miniz_oxide::deflate::compress_to_vec(&text, 6);
    assert_eq!(encoded("gzip", gzip(&text)).unwrap(), text);
    assert_eq!(encoded("X-GZIP", gzip(&text)).unwrap(), text);
    assert_eq!(encoded("deflate", zlib.clone()).unwrap(), text);
    assert_eq!(encoded("deflate", bare).unwrap(), text);
    assert_eq!(encoded("br", hex(BROTLI)).unwrap(), "ochre brotli สวัสดี ".repeat(20).as_bytes());
    assert_eq!(encoded("identity", text.clone()).unwrap(), text);
    assert_eq!(encoded("deflate, gzip", gzip(&zlib)).unwrap(), text);
    // Nothing in it, as with an answer to HEAD.
    assert_eq!(encoded("gzip", Vec::new()).unwrap(), b"");
    // Two members, then padding; and one without its checksum.
    assert_eq!(encoded("gzip", [gzip(b"one "), gzip(b"two"), vec![0; 9]].concat()).unwrap(), b"one two");
    let z = gzip(b"short");
    assert_eq!(encoded("gzip", z[..z.len() - 8].to_vec()).unwrap(), b"short");
}

#[test]
fn bombs_and_damage_are_refused() {
    let zeros = vec![0; MAX_BODY + 1];
    let bomb = gzip(&zeros);
    assert!(bomb.len() < 100_000);
    assert!(matches!(encoded("gzip", bomb), Err(Error::TooLarge)));
    assert!(matches!(encoded("deflate", miniz_oxide::deflate::compress_to_vec_zlib(&zeros, 6)), Err(Error::TooLarge)));
    assert!(matches!(encoded("br", hex(BROTLI_BOMB)), Err(Error::TooLarge)));
    assert!(matches!(encoded("gzip,gzip,gzip,gzip", gzip(b"x")), Err(Error::BadResponse(_))));
    assert!(matches!(encoded("zstd", b"x".to_vec()), Err(Error::BadResponse(_))));
    let mut wrong = gzip(b"checked");
    let at = wrong.len() - 6;
    wrong[at] ^= 1;
    assert!(matches!(encoded("gzip", wrong), Err(Error::BadResponse(_))));

    // Every cut and every changed byte: an error or some text, but never a panic or more than allowed.
    let zlib = miniz_oxide::deflate::compress_to_vec_zlib(b"some text, some text, and some more", 6);
    for (coding, whole) in [("gzip", gzip(b"some text, some text")), ("deflate", zlib), ("br", hex(BROTLI)), ("br", hex(BROTLI_BOMB))] {
        for i in 0..whole.len() {
            let _ = decode::decode(coding, whole[..i].to_vec(), 4096);
            for bit in 0..8 {
                let mut d = whole.clone();
                d[i] ^= 1 << bit;
                if let Ok(out) = decode::decode(coding, d, 4096) {
                    assert!(out.len() <= 4096);
                }
            }
        }
    }
    assert!(decode::decode("br", hex(BROTLI)[..20].to_vec(), 4096).is_err());
}

#[test]
fn answers_end_where_they_should() {
    let chunked = |b: &str| raw(format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{b}").as_bytes()).map(|r| r.body);
    assert_eq!(chunked("5;x=1\r\nhello\r\n1\r\n!\r\n0\r\nTrailer: 1\r\n\r\n").unwrap(), b"hello!");
    assert!(matches!(chunked("ffffffffffffffff\r\nx"), Err(Error::TooLarge)));
    assert!(matches!(chunked("fffffffffffffffff\r\nx"), Err(Error::BadResponse(_))));
    for bad in ["5\r\nhel", "+5\r\nhello\r\n0\r\n\r\n", "\r\n", "5\r\nhelloworld\r\n0\r\n\r\n", "5\r\nhello\r\n"] {
        assert!(matches!(chunked(bad), Err(Error::BadResponse(_))), "{bad:?}");
    }
    // Up to the end of the connection, also with a coding that is no chunks.
    assert_eq!(raw(b"HTTP/1.0 200 OK\r\n\r\nall of it").unwrap().body, b"all of it");
    assert_eq!(raw(b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200\r\nX: a\r\n  b\r\n\r\n").unwrap().header("x"), Some("a b"));
    let long = format!("HTTP/1.1 200 OK\r\nX: {}\r\n\r\n", "a".repeat(100_000));
    let many = format!("HTTP/1.1 200 OK\r\n{}\r\n", "X: a\r\n".repeat(20_000));
    let interim = "HTTP/1.1 100 Go on\r\n\r\n".repeat(100);
    for bad in [
        "",
        "HTTP/1.1 OK-ish\r\n\r\n",
        "HTTP/1.1 +20 OK\r\n\r\n",
        "HTTP/1.1 200 OK\r\nX: 1\r\n",
        "SSH-2.0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nshort",
        "HTTP/1.1 200 OK\r\nContent-Length: +5\r\n\r\nhello",
        "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Length: 6\r\n\r\nhello",
        &long,
        &many,
        &interim,
    ] {
        assert!(matches!(raw(bad.as_bytes()), Err(Error::BadResponse(_))), "{:?}", &bad[..bad.len().min(60)]);
    }
    let big = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", MAX_BODY + 1);
    assert!(matches!(raw(big.as_bytes()), Err(Error::TooLarge)));
}

#[test]
fn text_is_read_in_its_encoding() {
    let thai = [0xca, 0xc7, 0xd1, 0xca, 0xb4, 0xd5];
    let page = |head: &[u8]| charset::page(&[head, &thai].concat(), None);
    assert_eq!(charset::page(&thai, Some("text/html; charset=TIS-620")), "สวัสดี");
    assert_eq!(charset::page(&thai, Some("text/html; Charset = \"windows-874\"")), "สวัสดี");
    assert!(page(b"<META charset=tis-620>").ends_with("สวัสดี"));
    assert!(page(b"<meta http-equiv='Content-Type' content='text/html; charset=windows-874'>").ends_with("สวัสดี"));
    assert!(page(b"<!-- <meta charset=utf-8> --><meta charset='iso-8859-11'>").ends_with("สวัสดี"));
    // The header wins over the page, and a byte order mark over both.
    assert_eq!(charset::page(b"<meta charset=utf-8>\xe9", Some("text/html; charset=windows-1252")), "<meta charset=utf-8>é");
    assert_eq!(charset::page(b"\xef\xbb\xbf\xe0\xb8\x81", Some("text/html; charset=windows-1252")), "ก");
    assert_eq!(charset::page(b"\xff\xfe\x01\x0e", None), "ก");
    assert_eq!(charset::page(b"\x0e\x01", Some("text/html; charset=utf-16be")), "ก");
    assert_eq!(charset::page(b"\x93\xfa\x96\x7b", Some("text/html; charset=Shift_JIS")), "日本");
    // A page that says UTF-16 in ASCII cannot mean it.
    assert_eq!(charset::page("<meta charset=utf-16>ก".as_bytes(), None), "<meta charset=utf-16>ก");
    // Nothing said, or nonsense.
    assert_eq!(charset::page("ก".as_bytes(), Some("text/html; charset=klingon")), "ก");
    assert_eq!(charset::page(b"caf\xe9", None), "café");
    assert_eq!(charset::text(b"@charset \"windows-874\";\xa1", Some("text/css")), "@charset \"windows-874\";ก");
    for broken in ["<meta", "<meta charset", "<meta charset=", "<meta charset=\"", "<!--", "<!-->", "<", "@charset \""] {
        assert_eq!(charset::page(broken.as_bytes(), Some("charset")), broken);
        assert_eq!(charset::text(broken.as_bytes(), Some("charset=")), broken);
    }
}

// ---- requests ------------------------------------------------------------------------

#[test]
fn requests_say_who_asks() {
    let w = Web::new(|_| ok("", b"x"));
    w.get("http://a.test/p?q=1").unwrap();
    w.get("https://a.test:8443/").unwrap();
    w.client.send(&Request::get("http://a.test/").header("Accept", "image/png").header("Host", "evil.test").header("Content-Length", "9")).unwrap();
    let s = w.seen();
    assert!(s[0].head.starts_with("GET /p?q=1 HTTP/1.1\r\nHost: a.test\r\n"));
    assert!(s[0].get("user-agent").starts_with("Mozilla/5.0 (Ochre-OS; ") && s[0].get("user-agent").contains(" Ochre/"));
    assert_eq!((s[0].get("accept"), s[0].get("accept-encoding"), s[0].get("referer")), ("*/*", "gzip, deflate", ""));
    assert!(s[0].get("accept-language").starts_with("en"));
    assert_eq!((s[1].get("host"), s[1].get("accept-encoding")), ("a.test:8443", "gzip, deflate, br"));
    assert_eq!((s[2].get("host"), s[2].get("accept"), s[2].get("content-length")), ("a.test", "image/png", ""));
    // No header can end early and begin another.
    for (k, v) in [("X", "1\r\nEvil: 2"), ("X\r\nEvil", "1"), ("", "1"), ("X Y", "1"), ("X", "\0")] {
        assert!(matches!(w.client.send(&Request::get("http://a.test/").header(k, v)), Err(Error::BadRequest(_))));
    }
}

#[test]
fn forms_are_sent() {
    let w = Web::new(|_| ok("", b""));
    let body = form::urlencoded(&[("name", "สม ชาย&"), ("a\nb", "1+1=2")]);
    assert_eq!(body, "name=%E0%B8%AA%E0%B8%A1+%E0%B8%8A%E0%B8%B2%E0%B8%A2%26&a%0D%0Ab=1%2B1%3D2");
    w.client
        .send(&Request::post("https://a.test/form", form::URLENCODED, body.clone().into_bytes()).by(Initiator::Link(u("https://b.test/page?secret"))))
        .unwrap();
    let mut m = form::Multipart::new();
    m.text("say", "hi\nthere");
    m.file("f", "a\"\r\nX: b.txt", "text/plain", b"\0data\r\n");
    let (kind, data) = m.finish();
    w.client.send(&Request::post("http://a.test/file", &kind, data.clone())).unwrap();
    w.client.send(&Request::post("http://a.test/none", "text/plain", Vec::new())).unwrap();
    let s = w.seen();
    assert_eq!((s[0].method.as_str(), s[0].get("content-type"), &s[0].body), ("POST", form::URLENCODED, &body.into_bytes()));
    assert_eq!((s[0].get("origin"), s[0].get("referer")), ("https://b.test", "https://b.test/"));
    assert_eq!((s[1].get("content-type"), &s[1].body), (kind.as_str(), &data));
    let b = kind.split_once("boundary=").unwrap().1;
    let want = format!(
        "--{b}\r\nContent-Disposition: form-data; name=\"say\"\r\n\r\nhi\r\nthere\r\n--{b}\r\nContent-Disposition: form-data; \
         name=\"f\"; filename=\"a%22%0D%0AX: b.txt\"\r\nContent-Type: text/plain\r\n\r\n\0data\r\n\r\n--{b}--\r\n"
    );
    assert_eq!(String::from_utf8(data).unwrap(), want);
    assert_eq!(s[2].get("content-length"), "0");
}

#[test]
fn a_page_is_named_to_its_own_site_only() {
    let w = Web::new(|_| ok("", b""));
    let page = Initiator::Resource(u("https://a.test/secret?x=1"));
    for to in ["https://a.test/i", "https://b.test/i", "http://a.test/i"] {
        w.client.send(&Request::get(to).by(page.clone())).unwrap();
    }
    let from: Vec<String> = w.seen().iter().map(|s| s.get("referer").to_owned()).collect();
    assert_eq!(from, ["https://a.test/secret?x=1", "https://a.test/", ""]);
}

#[test]
fn redirects_change_the_request_as_they_should() {
    let w = Web::new(|r| match r.path.strip_prefix("/go/").and_then(|p| p.parse().ok()) {
        Some(status) => redirect(status, "../end?x=http://y/"),
        None => ok("", r.method.as_bytes()),
    });
    for (status, after) in [(301, "GET"), (302, "GET"), (303, "GET"), (307, "POST"), (308, "POST")] {
        let r = w.client.send(&Request::post(&format!("http://a.test/go/{status}"), "text/plain", b"body".to_vec())).unwrap();
        assert_eq!((r.url.as_str(), r.body.as_slice()), ("http://a.test/end?x=http://y/", after.as_bytes()), "{status}");
        let last = w.seen().pop().unwrap();
        assert_eq!(last.body, if after == "POST" { b"body".to_vec() } else { Vec::new() });
        assert_eq!(last.get("content-type").is_empty(), after == "GET");
    }
    let r = w.client.send(&Request { method: Method::Head, ..Request::get("http://a.test/go/303") });
    assert_eq!((r.unwrap().status, w.seen().pop().unwrap().method.as_str()), (200, "HEAD"));
    let r = w.client.send(&Request { follow: false, ..Request::get("http://a.test/go/302") }).unwrap();
    assert_eq!((r.status, r.body.as_slice()), (302, b"moved".as_slice()));
}

#[test]
fn redirects_have_limits() {
    let w = Web::new(|r| match r.path.as_str() {
        "/loop" => redirect(302, "/loop"),
        "/down" => redirect(302, "http://a.test/plain"),
        "/up" => redirect(301, "https://a.test/end"),
        "/away" => redirect(307, "http://b.test/end"),
        "/script" => redirect(302, "javascript:alert(1)"),
        _ => ok("", b"end"),
    });
    assert!(matches!(w.get("http://a.test/loop"), Err(Error::TooManyRedirects)));
    assert_eq!(w.seen().len(), 21);
    // Never from encrypted to not encrypted; the other way is fine.
    assert!(matches!(w.get("https://a.test/down"), Err(Error::BadResponse(_))));
    assert_eq!(w.seen().pop().unwrap().path, "/down");
    assert!(w.get("http://a.test/up").unwrap().secure.is_some());
    assert_eq!(w.get("http://a.test/script").unwrap().status, 302);
    // A password for one server is not for the next.
    w.client.send(&Request::get("http://a.test/away").header("Authorization", "Basic x").header("Cookie", "a=1").header("X-Other", "1")).unwrap();
    let (last, first) = (w.seen().pop().unwrap(), w.seen().iter().rev().nth(1).unwrap().clone());
    assert_eq!((first.get("authorization"), first.get("cookie")), ("Basic x", "a=1"));
    assert_eq!((last.get("host"), last.get("authorization"), last.get("cookie"), last.get("x-other")), ("b.test", "", "", "1"));
}

#[test]
fn files_come_in_parts() {
    let w = Web::new(|r| match r.path.as_str() {
        "/moved" => redirect(302, "/file"),
        "/none" => (b"HTTP/1.1 404 No\r\nContent-Length: 4\r\n\r\nnone".to_vec(), true),
        _ => ok("", &vec![7; 100_000]),
    });
    let load = |url: &str, limit, most: usize| {
        let (mut got, mut whole) = (0, None);
        let r = w.client.stream(&Request { limit, ..Request::get(url) }, &mut |part, size| {
            (got, whole) = (got + part.len(), size);
            got < most
        });
        (r.map(|r| (r.status, r.body.len())).map_err(|e| e.code()), got, whole)
    };
    assert_eq!(load("http://a.test/moved", 100_000, usize::MAX), (Ok((200, 0)), 100_000, Some(100_000)));
    assert_eq!(w.seen().pop().unwrap().get("accept-encoding"), "identity");
    assert_eq!(load("http://a.test/file", 99_999, usize::MAX).0, Err(-abi::err::E2BIG));
    assert_eq!(load("http://a.test/none", 1, usize::MAX), (Ok((404, 0)), 0, None));
    assert_eq!(load("http://a.test/file", 100_000, 1).0, Err(-abi::err::EINTR));
}

#[test]
fn failures_say_what_happened() {
    let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let fake = Fake { port: free, start: Instant::now(), later: Arc::default(), connected: Arc::default(), secrecy: Arc::default() };
    let e = Client::with_system(Box::new(fake)).send(&Request::get("http://a.test/")).err().unwrap();
    assert_eq!((e.code(), e.to_string().as_str()), (-abi::err::ECONNREFUSED, "connection refused"));
    assert_eq!(Error::Net(-abi::err::ENOENT).to_string(), "server name not found");
    assert_eq!(Error::Net(-abi::err::ETIMEDOUT).to_string(), "timed out");
    assert!(matches!(Client::new().send(&Request::get("ftp://a/")), Err(Error::BadUrl)));

    // One byte now and then does not keep a caller waiting for ever.
    let w = Web::new(|_| (b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n".to_vec(), true));
    let later = w.later.clone();
    let slow = std::thread::spawn(move || {
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(100));
            later.fetch_add(20_000, SeqCst);
        }
    });
    let e = w.get("http://a.test/").err().unwrap();
    assert_eq!(e.code(), -abi::err::ETIMEDOUT);
    slow.join().unwrap();
}

// ---- connections ---------------------------------------------------------------------

#[test]
fn connections_are_used_again() {
    let w = Web::new(|r| match r.path.as_str() {
        "/close" => ok("Connection: close\r\n", b"x"),
        "/one" => ok("Keep-Alive: timeout=2\r\n", b"x"),
        "/chunks" => (b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1\r\nx\r\n0\r\n\r\n".to_vec(), true),
        "/extra" => (b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\nxHTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nevil".to_vec(), true),
        "/both" => (b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\n1\r\nx\r\n0\r\n\r\n".to_vec(), true),
        _ => ok("", b"x"),
    });
    let mut n = 0;
    let mut go = |url: &str, new: usize| {
        assert_eq!(w.get(url).unwrap().body, b"x", "{url}");
        n += new;
        assert_eq!(w.connections(), n, "{url}");
    };
    go("http://a.test/", 1);
    go("http://a.test/chunks", 0);
    go("http://a.test/", 0);
    // Another name, port or encryption is another server.
    go("http://b.test/", 1);
    go("http://a.test:81/", 1);
    go("https://a.test/", 1);
    go("http://a.test/close", 0);
    go("http://a.test/", 1);
    // Bytes nobody asked for must not pass for the next answer.
    go("http://a.test/extra", 0);
    go("http://a.test/", 1);
    go("http://a.test/both", 0);
    go("http://a.test/one", 1);
    w.wait(3);
    go("http://a.test/", 1);
    w.wait(31);
    go("http://a.test/", 1);
}

#[test]
fn a_connection_that_ended_is_replaced() {
    // The server says nothing and closes after the first answer on every connection.
    let count = Arc::new(AtomicUsize::new(0));
    let c = count.clone();
    let w = Web::new(move |r| if c.fetch_add(1, SeqCst) == 1 && r.connection == 0 { (Vec::new(), false) } else { ok("", b"x") });
    w.get("http://a.test/").unwrap();
    // The second request reaches a server that closes instead of answering.
    assert_eq!(w.get("http://a.test/").unwrap().body, b"x");
    assert_eq!((w.connections(), count.load(SeqCst)), (2, 3));

    // A form is never sent twice, so it does not go on an old connection at all.
    let w = Web::new(|r| if r.method == "POST" { (Vec::new(), false) } else { ok("", b"x") });
    w.get("http://a.test/").unwrap();
    assert!(w.client.send(&Request::post("http://a.test/", "text/plain", b"x".to_vec())).is_err());
    assert_eq!((w.seen().len(), w.connections()), (2, 2));
}

#[test]
fn many_requests_at_once_share_six_connections() {
    let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (n, m) = (now.clone(), most.clone());
    let w = Web::new(move |r| {
        m.fetch_max(n.fetch_add(1, SeqCst) + 1, SeqCst);
        std::thread::sleep(Duration::from_millis(20));
        n.fetch_sub(1, SeqCst);
        ok("", r.path.as_bytes())
    });
    std::thread::scope(|s| {
        for i in 0..20 {
            let w = &w;
            s.spawn(move || {
                for k in 0..3 {
                    let path = format!("/{i}/{k}");
                    assert_eq!(w.get(&format!("http://a.test{path}")).unwrap().body, path.as_bytes());
                }
            });
        }
    });
    assert_eq!(w.seen().len(), 60);
    assert!((2..=6).contains(&most.load(SeqCst)) && w.connections() <= 12, "{} {}", most.load(SeqCst), w.connections());
}

// ---- cookies -------------------------------------------------------------------------

const USER: Initiator = Initiator::User;

fn jar(from: &str, lines: &[&str]) -> Jar {
    let mut j = Jar::new();
    lines.iter().for_each(|l| j.set(l, &u(from), &USER, NOW));
    j
}

fn sent(j: &mut Jar, to: &str) -> String {
    j.header(&u(to), &USER, Method::Get, NOW)
}

#[test]
fn cookies_go_where_they_belong() {
    let mut j = jar("https://www.a.co.th/shop/cart", &["own=1", "all=2; Domain=.A.co.th; Path=/", "deep=3; Path=/shop/cart", "safe=4; Secure; Path=/"]);
    assert_eq!(sent(&mut j, "https://www.a.co.th/shop/cart?x"), "deep=3; own=1; all=2; safe=4");
    assert_eq!(sent(&mut j, "https://www.a.co.th/shopping"), "all=2; safe=4");
    assert_eq!(sent(&mut j, "http://www.a.co.th/shop/"), "own=1; all=2");
    assert_eq!(sent(&mut j, "https://x.a.co.th/shop/"), "all=2");
    assert_eq!(sent(&mut j, "https://nota.co.th/"), "");
    // Not for others, and not for everybody with the same ending.
    for d in ["b.co.th", "co.th", "th", "x.www.a.co.th", "ww.a.co.th", "."] {
        let n = jar("https://www.a.co.th/", &[&format!("x=1; Domain={d}")]).len();
        assert_eq!(n, usize::from(d == "."), "{d}");
    }
    assert!(jar("http://me.github.io/", &["x=1; Domain=github.io"]).is_empty());
    assert!(jar("http://10.0.0.1/", &["x=1; Domain=0.0.1"]).is_empty());
    let mut j = jar("http://10.0.0.1/", &["x=1; Domain=10.0.0.1"]);
    assert_eq!(sent(&mut j, "http://10.0.0.1/"), "x=1");
}

#[test]
fn cookies_end() {
    let mut j = jar(
        "http://a.test/",
        &[
            "session=1",
            "short=1; Max-Age=10",
            "date=1; Expires=Fri, 15-Jan-2027 08:00:10 GMT",
            "both=1; Max-Age=100; Expires=Thu, 01 Jan 1970 00:00:00 GMT",
            "over=1; Max-Age=0",
            "minus=1; Max-Age=-5",
            "odd=1; Max-Age=1x; Expires=soon",
            "far=1; Max-Age=99999999999999999999999",
        ],
    );
    assert_eq!(sent(&mut j, "http://a.test/"), "session=1; short=1; date=1; both=1; odd=1; far=1");
    assert_eq!(j.header(&u("http://a.test/"), &USER, Method::Get, NOW + 11), "session=1; both=1; odd=1; far=1");
    assert_eq!(j.header(&u("http://a.test/"), &USER, Method::Get, NOW + 401 * 86_400), "session=1; odd=1");
    // A server deletes one by setting it again.
    j.set("session=; Max-Age=0", &u("http://a.test/"), &USER, NOW);
    assert!(!sent(&mut j, "http://a.test/").contains("session"));
    assert_eq!(date::parse("Sun, 06 Nov 1994 08:49:37 GMT"), Some(784_111_777));
    assert_eq!(date::parse("Sunday, 06-Nov-94 08:49:37 GMT"), Some(784_111_777));
    assert_eq!(date::parse("Sun Nov  6 08:49:37 1994"), Some(784_111_777));
    assert_eq!(date::parse("Tue, 29 Feb 2028 00:00:00 GMT"), Some(1_835_395_200));
    for bad in
        ["", "now", "Sun, 32 Nov 1994 08:49:37 GMT", "Sun, 06 Nov 1994 25:49:37 GMT", "06 Nov 1994", "99999999999999999999:1:1 1 jan 2000", "ก 1 มกราคม 2570"]
    {
        assert_eq!(date::parse(bad), None, "{bad}");
    }
}

#[test]
fn other_sites_get_only_what_is_allowed() {
    let mut j = jar("https://a.com/", &["strict=1; SameSite=Strict", "lax=1; SameSite=Lax", "plain=1", "none=1; SameSite=None; Secure"]);
    let mut ask = |by: Initiator, m| j.header(&u("https://a.com/"), &by, m, NOW);
    let (own, other) = (u("https://www.a.com/x"), u("https://b.com/"));
    let all = "strict=1; lax=1; plain=1; none=1";
    assert_eq!(ask(USER, Method::Get), all);
    assert_eq!(ask(Initiator::Link(own.clone()), Method::Post), all);
    assert_eq!(ask(Initiator::Resource(own), Method::Get), all);
    assert_eq!(ask(Initiator::Link(other.clone()), Method::Get), "lax=1; plain=1; none=1");
    assert_eq!(ask(Initiator::Link(other.clone()), Method::Post), "none=1");
    assert_eq!(ask(Initiator::Resource(other.clone()), Method::Get), "none=1");
    // The same name without encryption is not the same site.
    assert_eq!(ask(Initiator::Resource(u("http://a.com/")), Method::Get), "none=1");
    // A picture from elsewhere can only set cookies that are for that.
    let mut j = Jar::new();
    for line in ["a=1", "b=1; SameSite=Strict", "c=1; SameSite=None; Secure"] {
        j.set(line, &u("https://a.com/"), &Initiator::Resource(other.clone()), NOW);
    }
    assert_eq!(sent(&mut j, "https://a.com/"), "c=1");
}

#[test]
fn odd_cookies_are_refused() {
    let long = format!("a={}", "x".repeat(4096));
    for bad in [
        "",
        "=",
        "a=1\0",
        "a=1\x07b",
        &long,
        "n=1; SameSite=None",
        "__Secure-a=1",
        "__Host-a=1; Secure",
        "__Host-a=1; Secure; Path=/; Domain=a.com",
        "=__Host-a=1; Secure; Path=/",
    ] {
        assert!(jar("https://a.com/x/", &[bad]).is_empty(), "{bad}");
    }
    assert!(jar("http://a.com/", &["a=1; Secure"]).is_empty());
    assert_eq!(jar("https://a.com/x/", &["__Host-a=1; Secure; Path=/", "__Secure-b=1; Secure", "alone"]).len(), 3);
    // A cookie for HTTPS cannot be replaced without it.
    let mut j = jar("https://a.com/", &["id=good; Secure; Domain=a.com"]);
    j.set("id=evil; Domain=a.com", &u("http://a.com/"), &USER, NOW);
    j.set("id=evil", &u("http://www.a.com/"), &USER, NOW);
    assert_eq!(sent(&mut j, "https://www.a.com/"), "id=good");
}

#[test]
fn scripts_never_see_http_only() {
    let page = u("https://a.com/");
    let mut j = jar("https://a.com/", &["id=secret; HttpOnly", "theme=dark"]);
    assert_eq!(j.for_script(&page, NOW), "theme=dark");
    j.set_from_script("id=mine", &page, NOW);
    j.set_from_script("id=; Max-Age=0", &page, NOW);
    j.set_from_script("new=1; HttpOnly", &page, NOW);
    j.set_from_script("theme=light", &page, NOW);
    assert_eq!(j.for_script(&page, NOW), "theme=light");
    assert_eq!(sent(&mut j, "https://a.com/"), "id=secret; theme=light");
}

#[test]
fn cookies_are_kept_in_a_file() {
    let mut j = jar("https://a.com/", &["s=1", "a=x\ty\\t; Max-Age=100; HttpOnly", "b=2; Max-Age=100; SameSite=Strict; Domain=a.com; Path=/p"]);
    assert!(j.take_changed() && !j.take_changed());
    let text = j.serialize(NOW);
    let mut k = Jar::parse(&text, NOW);
    assert_eq!((k.len(), k.serialize(NOW)), (2, text.clone()));
    assert_eq!(sent(&mut k, "https://a.com/p"), "b=2; a=x\ty\\t");
    assert_eq!(k.for_script(&u("https://a.com/p"), NOW), "b=2");
    assert!(Jar::parse(&text, NOW + 100).is_empty());
    // Damaged: cut and changed everywhere.
    for i in 0..text.len() {
        Jar::parse(&text[..i], NOW);
        let mut b = text.clone().into_bytes();
        b[i] = b'\t';
        Jar::parse(&String::from_utf8(b).unwrap(), NOW);
    }
    j.clear();
    assert!(j.take_changed() && j.serialize(NOW).is_empty());
}

#[test]
fn cookies_have_limits() {
    let mut j = Jar::new();
    for i in 0..300 {
        j.set(&format!("c{i}=1; Max-Age=1000"), &u(&format!("https://h{i}.a.com/")), &USER, NOW + i);
    }
    assert_eq!(j.len(), 180);
    for i in 0..3500u64 {
        j.set(&format!("c={}; Max-Age=1000", "x".repeat(1000)), &u(&format!("https://h{i}.test/")), &USER, NOW + i);
    }
    assert!(j.len() <= 3000);
    assert!((900_000..=1 << 20).contains(&j.serialize(NOW).len()));
    let mut j = Jar::new();
    for i in 0..100 {
        j.set(&format!("c{i}={}", "x".repeat(1000)), &u("https://a.com/"), &USER, NOW);
    }
    assert!(sent(&mut j, "https://a.com/").len() <= 16 * 1024);
}

#[test]
fn cookies_travel_with_requests() {
    let answer = |r: &Seen| match r.path.as_str() {
        "/login" => {
            (b"HTTP/1.1 302 Go\r\nSet-Cookie: id=7; Path=/; HttpOnly\r\nSet-Cookie: b=2\r\nLocation: /home\r\nContent-Length: 0\r\n\r\n".to_vec(), true)
        }
        "/away" => redirect(302, "http://b.com/x"),
        _ => ok("", r.get("cookie").as_bytes()),
    };
    let w = Web::with(answer, |c| c.with_cookies(Jar::new()));
    assert_eq!(w.get("http://a.com/login").unwrap().body, b"id=7; b=2");
    assert_eq!(w.get("http://a.com/away").unwrap().body, b"");
    assert_eq!(w.client.send(&Request::get("http://a.com/").header("Cookie", "fake=1")).unwrap().body, b"id=7; b=2");
    w.client.cookies(Jar::clear);
    assert_eq!(w.get("http://a.com/").unwrap().body, b"");
}

// ---- the cache -----------------------------------------------------------------------

#[test]
fn the_cache_does_what_servers_say() {
    let count = AtomicUsize::new(0);
    let answer = move |r: &Seen| {
        let n = count.fetch_add(1, SeqCst).to_string();
        let same = r.get("if-none-match") == "\"v1\"" || !r.get("if-modified-since").is_empty();
        match r.path.as_str() {
            "/etag" if same => (b"HTTP/1.1 304 Same\r\nCache-Control: max-age=60\r\nX-New: 1\r\n\r\n".to_vec(), true),
            "/etag" | "/changed" => ok("ETag: \"v1\"\r\nCache-Control: no-cache\r\nSet-Cookie: n=1\r\n", n.as_bytes()),
            "/age" => ok("Cache-Control: public, max-age=100\r\nAge: 40\r\n", n.as_bytes()),
            "/expires" => ok("Date: Fri, 15 Jan 2027 08:00:00 GMT\r\nExpires: Fri, 15 Jan 2027 08:01:00 GMT\r\n", n.as_bytes()),
            "/guess" => ok("Date: Fri, 15 Jan 2027 08:00:00 GMT\r\nLast-Modified: Fri, 15 Jan 2027 07:43:20 GMT\r\n", n.as_bytes()),
            "/never" => ok("Cache-Control: no-store, max-age=100\r\nETag: \"v1\"\r\n", n.as_bytes()),
            "/vary" => ok("Cache-Control: max-age=100\r\nVary: Accept\r\n", n.as_bytes()),
            "/star" => ok("Cache-Control: max-age=100\r\nVary: *\r\n", n.as_bytes()),
            "/moved" => (b"HTTP/1.1 301 Gone\r\nCache-Control: max-age=100\r\nLocation: /age\r\nContent-Length: 0\r\n\r\n".to_vec(), true),
            _ => ok("", n.as_bytes()),
        }
    };
    let w = Web::with(answer, |c| c.with_cache(None));
    let get = |p: &str| w.get(&format!("http://a.test{p}")).unwrap();
    let asked = || w.seen().len();
    let once = |p: &str, secs: u64| {
        let first = get(p).body;
        let n = asked();
        let again = get(p);
        assert_eq!((again.body == first, again.from_cache, asked()), (true, true, n), "{p}");
        w.wait(secs);
        get(p);
        assert_eq!(asked(), n + 1, "{p}");
    };
    once("/age", 61);
    once("/expires", 61);
    once("/guess", 101);
    for p in ["/never", "/star", "/plain"] {
        let a = get(p).body;
        assert_ne!(get(p).body, a, "{p}");
    }
    // Asked, and still the same: the text from before with the new headers, without the cookie.
    let a = get("/etag");
    let b = get("/etag");
    assert_eq!((b.status, &b.body, b.from_cache, b.header("x-new"), b.header("set-cookie")), (200, &a.body, true, Some("1"), None));
    let n = asked();
    assert!(get("/etag").from_cache && asked() == n);
    // Reload asks all the same.
    let check = |p: &str, cache| w.client.send(&Request { cache, ..Request::get(&format!("http://a.test{p}")) }).unwrap();
    assert!(check("/etag", CacheMode::Check).from_cache && asked() == n + 1);
    assert!(!check("/etag", CacheMode::Off).from_cache && asked() == n + 2);
    let a = get("/changed").body;
    assert_ne!(get("/changed").body, a);
    // It depends on what was asked for.
    let accept = |a: &str| w.client.send(&Request::get("http://a.test/vary").header("Accept", a)).unwrap().from_cache;
    assert_eq!([accept("a"), accept("a"), accept("b"), accept("b")], [false, true, false, true]);
    // Redirects are kept, too.
    get("/moved");
    let n = asked();
    assert_eq!((get("/moved").url.as_str(), asked()), ("http://a.test/age", n));
    // A form for an address makes what is kept of it old.
    w.client.send(&Request::post("http://a.test/age", "text/plain", Vec::new())).unwrap();
    assert!(!get("/age").from_cache);
    w.client.clear_cache();
    assert!(!get("/age").from_cache);
}

#[test]
fn the_cache_outlives_the_program() {
    let dir = std::env::temp_dir().join(format!("ochre-http-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.to_str().unwrap().replace('\\', "/");
    let answer = |r: &Seen| ok("Cache-Control: max-age=100\r\n", format!("{} {}", r.path, r.connection).as_bytes());
    let p = path.clone();
    let start = move || Web::with(answer, |c| c.with_cache(Some(&p)));
    let first = start().get("https://a.test/x").unwrap();
    std::fs::write(dir.join("other.txt"), "not of the cache").unwrap();
    let w = start();
    let again = w.get("https://a.test/x").unwrap();
    assert!(again.from_cache && w.seen().is_empty() && again.body == first.body);
    assert_eq!(again.secure.map(|s| s.version), Some("TLS 1.3"));
    // Damaged files are not used.
    let file = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).find(|p| p.extension().is_some_and(|e| e == "cache")).unwrap();
    let good = std::fs::read(&file).unwrap();
    for i in (0..good.len()).step_by(7) {
        let mut bad = good.clone();
        bad[i] ^= 0x20;
        for data in [&good[..i], &bad] {
            std::fs::write(&file, data).unwrap();
            let r = start().get("https://a.test/x").unwrap();
            assert!(r.body.starts_with(b"/x") && r.status == 200);
        }
    }
    w.client.clear_cache();
    let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left, ["other.txt"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_cache_stays_small() {
    let w = Web::with(|_| ok("Cache-Control: max-age=100\r\n", &vec![1; 3 << 20]), |c| c.with_cache(None));
    for i in 0..8 {
        w.get(&format!("http://a.test/{i}")).unwrap();
    }
    let kept = (0..8).filter(|i| w.get(&format!("http://a.test/{i}")).unwrap().from_cache).count();
    assert!(kept <= 5, "{kept}");
}

// ---- certificates --------------------------------------------------------------------

#[test]
fn an_identity_is_for_the_requests_that_name_it() {
    let w = Web::with(
        |r| match r.path.as_str() {
            "/there" => redirect(302, "https://b.test/x"),
            "/here" => redirect(302, "/x"),
            _ => ok("Cache-Control: max-age=100\r\n", b"x"),
        },
        |c| c.with_cache(None),
    );
    let file = |n: &str| std::fs::read(format!("{}/../../net/tls/tests/data/{n}", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let new = || crate::net::Identity::new(&file("p256.pem"), &file("p256.key")).unwrap();
    let (one, two) = (new(), new());
    let go = |req: Request| w.client.send(&req).unwrap();
    let get = |url: &str| Request::get(url);
    let mut n = 0;
    // What the connections since the last time were like.
    let mut since = || {
        let all = w.secrecy.lock().unwrap()[n..].to_vec();
        n += all.len();
        all
    };
    let with = |host: &str, id: u64, check: bool| (host.to_owned(), (id, check));

    go(get("https://a.test/x").identity(one.clone()));
    assert_eq!(since(), [with("a.test", one.id, false)]);
    // Not the connection, and not what the cache has.
    assert!(!go(get("https://a.test/x")).from_cache);
    assert_eq!(since(), [with("a.test", 0, false)]);
    assert!(go(get("https://a.test/x")).from_cache);
    assert!(!go(get("https://a.test/x").identity(one.clone())).from_cache);
    assert_eq!(since(), []);
    go(get("https://a.test/x").identity(two.clone()));
    assert_eq!(since(), [with("a.test", two.id, false)]);
    // A connection that nobody checked is not good enough for who wants it.
    assert!(!go(get("https://a.test/x").check_revoked()).from_cache);
    assert_eq!(since(), [with("a.test", 0, true)]);

    go(get("https://a.test/here").identity(one.clone()));
    assert_eq!(since(), []);
    // Another server does not get to see it, but is checked like the first.
    go(get("https://a.test/there").identity(one.clone()).check_revoked());
    assert_eq!(since(), [with("a.test", one.id, true), with("b.test", 0, true)]);

    let e = w.client.send(&get("http://a.test/x").identity(one.clone()));
    assert!(matches!(e, Err(Error::BadRequest(_))));
    assert_eq!(since(), []);
    // Nothing of the key gets into a log.
    assert_eq!(format!("{one:?}"), format!("Identity({})", one.id));
}
