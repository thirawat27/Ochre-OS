//! Talks to printers on the network: IPP (RFC 8010 and 8011) over HTTP, as IPP Everywhere wants it.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use alovira::tr;

const PORT: u16 = 631;
const PATH: &str = "/ipp/print";
/// Longer answers are not read.
const MOST: u64 = 4 << 20;
const PATIENCE: Duration = Duration::from_secs(30);

const PRINT_JOB: u16 = 0x0002;
const GET_ATTRIBUTES: u16 = 0x000b;

/// The kinds of values that are written or read here.
mod tag {
    pub const OPERATION: u8 = 1;
    pub const JOB: u8 = 2;
    pub const END: u8 = 3;
    pub const INTEGER: u8 = 0x21;
    pub const ENUM: u8 = 0x23;
    pub const NAME: u8 = 0x42;
    pub const KEYWORD: u8 = 0x44;
    pub const URI: u8 = 0x45;
    pub const CHARSET: u8 = 0x47;
    pub const LANGUAGE: u8 = 0x48;
    pub const MIME: u8 = 0x49;
}

/// Where a printer is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    /// As HTTP writes it, with brackets around IPv6.
    host: String,
    port: u16,
    path: String,
}

impl Address {
    /// `192.168.1.20`, `printer.local:631` or `ipp://printer/ipp/print`.
    pub fn read(text: &str) -> Result<Self, String> {
        let bad = || format!("{} {text:?}", tr("This is not the address of a printer:"));
        let text = text.trim();
        if text.starts_with("ipps://") || text.starts_with("https://") {
            return Err(tr("Encrypted connections to printers are not supported. Use an address with ipp://").into());
        }
        let rest = text.strip_prefix("ipp://").map(|r| (r, PORT)).or(text.strip_prefix("http://").map(|r| (r, 80)));
        let (rest, port) = rest.unwrap_or((text, PORT));
        let (place, path) = rest.split_once('/').map_or((rest, PATH.to_owned()), |(p, path)| (p, format!("/{path}")));
        let (host, port) = match place.rfind(':').filter(|i| !place[*i..].contains(']')) {
            Some(i) if !place[..i].contains(':') || place.starts_with('[') => (&place[..i], place[i + 1..].parse().map_err(|_| bad())?),
            // More than one colon: IPv6 without brackets.
            Some(_) => return Err(bad()),
            None => (place, port),
        };
        let fits = |c: char| c.is_ascii_alphanumeric() || "-._:[]%".contains(c);
        if host.is_empty() || !host.chars().all(fits) || !path.bytes().all(|b| (0x21..0x7f).contains(&b)) || port == 0 {
            return Err(bad());
        }
        Ok(Self { host: host.into(), port, path: if path == "/" { PATH.into() } else { path } })
    }

    fn uri(&self) -> String {
        format!("ipp://{}:{}{}", self.host, self.port, self.path)
    }
}

/// One value of an answer.
#[derive(Clone, Debug, PartialEq)]
enum Value {
    Number(i32),
    Text(String),
    Other,
}

/// What a printer answers: a status, and names with their values.
#[derive(Debug, PartialEq)]
struct Answer {
    status: u16,
    all: Vec<(String, Vec<Value>)>,
}

impl Answer {
    fn read(data: &[u8]) -> Option<Self> {
        let mut rest = data.get(8..)?;
        let mut take = |n: usize| {
            let (a, b) = rest.split_at_checked(n)?;
            rest = b;
            Some(a)
        };
        let mut all: Vec<(String, Vec<Value>)> = Vec::new();
        loop {
            let kind = take(1)?[0];
            if kind == tag::END {
                break;
            }
            // The start of a group.
            if kind < 0x10 {
                continue;
            }
            let mut piece = || {
                let n = take(2)?;
                take(usize::from(u16::from_be_bytes([n[0], n[1]])))
            };
            let (name, value) = (piece()?, piece()?);
            let value = match (kind, value) {
                (tag::INTEGER | tag::ENUM, [a, b, c, d]) => Value::Number(i32::from_be_bytes([*a, *b, *c, *d])),
                (0x40..=0x4f, v) => Value::Text(String::from_utf8_lossy(v).into_owned()),
                _ => Value::Other,
            };
            // Without a name it is one more value of the one before.
            match all.last_mut() {
                Some(l) if name.is_empty() => l.1.push(value),
                _ => all.push((String::from_utf8_lossy(name).into_owned(), vec![value])),
            }
        }
        Some(Self { status: u16::from_be_bytes([data[2], data[3]]), all })
    }

    fn values(&self, name: &str) -> &[Value] {
        self.all.iter().find(|a| a.0 == name).map_or(&[], |a| &a.1)
    }

    fn has(&self, name: &str, text: &str) -> bool {
        self.values(name).iter().any(|v| matches!(v, Value::Text(t) if t == text))
    }

    fn text(&self, name: &str) -> Option<&str> {
        self.values(name).iter().find_map(|v| if let Value::Text(t) = v { Some(t.as_str()) } else { None })
    }

    fn number(&self, name: &str) -> Option<i32> {
        self.values(name).iter().find_map(|v| if let Value::Number(n) = v { Some(*n) } else { None })
    }

    /// Statuses below 0x100 mean that it worked.
    fn checked(self) -> Result<Self, String> {
        if self.status < 0x100 {
            return Ok(self);
        }
        let why = match self.status {
            0x0401..=0x0403 => tr("The printer does not let you print."),
            0x0406 => tr("There is no printer at this address."),
            0x040a => tr("The printer does not know this kind of document."),
            0x0506 | 0x0507 => tr("The printer takes no documents now."),
            _ => tr("The printer refused the document."),
        };
        let more = self.text("status-message").map(|m| format!(" {m}")).unwrap_or_default();
        Err(format!("{why} (0x{:04x}{more})", self.status))
    }
}

struct Request(Vec<u8>);

impl Request {
    fn new(operation: u16, to: &Address) -> Self {
        let mut r = Self(vec![2, 0]);
        r.0.extend(operation.to_be_bytes());
        r.0.extend(1u32.to_be_bytes());
        r.0.push(tag::OPERATION);
        r.add(tag::CHARSET, "attributes-charset", b"utf-8");
        r.add(tag::LANGUAGE, "attributes-natural-language", b"en");
        r.add(tag::URI, "printer-uri", to.uri().as_bytes());
        r.add(tag::NAME, "requesting-user-name", b"user");
        r
    }

    /// Without a name it is one more value of the one before.
    fn add(&mut self, kind: u8, name: &str, value: &[u8]) {
        self.0.push(kind);
        for part in [name.as_bytes(), value] {
            self.0.extend((part.len() as u16).to_be_bytes());
            self.0.extend(part);
        }
    }
}

fn no_printer(e: std::io::Error) -> String {
    let why = match e.kind() {
        ErrorKind::TimedOut | ErrorKind::WouldBlock => tr("it does not answer").to_owned(),
        _ => e.to_string(),
    };
    format!("{}: {why}", tr("Cannot reach the printer"))
}

fn send(to: &Address, body: &[&[u8]]) -> Result<Answer, String> {
    let host = to.host.trim_start_matches('[').trim_end_matches(']');
    let places = (host, to.port).to_socket_addrs().map_err(no_printer)?;
    let mut last = None;
    let mut stream = None;
    for p in places {
        match TcpStream::connect_timeout(&p, PATIENCE / 3) {
            Ok(s) => {
                stream = Some(s);
                break;
            }
            Err(e) => last = Some(e),
        }
    }
    let mut stream = stream.ok_or_else(|| last.map_or_else(|| tr("Cannot reach the printer").to_owned(), no_printer))?;
    _ = stream.set_read_timeout(Some(PATIENCE));
    _ = stream.set_write_timeout(Some(PATIENCE));
    let long: usize = body.iter().map(|b| b.len()).sum();
    let head = format!(
        "POST {} HTTP/1.1\r\nHost: {}:{}\r\nContent-Type: application/ipp\r\nContent-Length: {long}\r\nConnection: close\r\n\r\n",
        to.path, to.host, to.port
    );
    // A printer that refuses may close before it has read everything, and its answer tells why.
    let sent = stream.write_all(head.as_bytes()).and_then(|()| body.iter().try_for_each(|b| stream.write_all(b)));
    let mut all = Vec::new();
    let got = read_answer(&mut stream, &mut all);
    match got {
        Ok(Some(body)) => Answer::read(&body).ok_or_else(|| tr("This is not a printer, or it does not understand IPP.").to_owned())?.checked(),
        Ok(None) => Err(tr("This is not a printer, or it does not understand IPP.").into()),
        Err(e) => Err(no_printer(sent.err().unwrap_or(e))),
    }
}

/// The body of an answer, or `None` if it is none of a printer.
fn read_answer(stream: &mut impl Read, all: &mut Vec<u8>) -> std::io::Result<Option<Vec<u8>>> {
    let mut stream = stream.take(MOST);
    let mut some = [0; 8192];
    loop {
        // Printers may say first that they go on listening.
        while let Some(end) = all.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&all[..end]).to_ascii_lowercase();
            let code = head.strip_prefix("http/1.").and_then(|h| h.get(2..5)).and_then(|c| c.parse::<u16>().ok());
            match code {
                Some(100..200) => _ = all.drain(..end + 4),
                Some(200) => {
                    let field = |name: &str| head.lines().find_map(|l| l.strip_prefix(name)).map(str::trim);
                    let body = &all[end + 4..];
                    if field("transfer-encoding:").is_some_and(|t| t.contains("chunked")) {
                        if let Some(whole) = chunks(body) {
                            return Ok(whole);
                        }
                    } else if let Some(n) = field("content-length:").and_then(|n| n.parse::<usize>().ok())
                        && body.len() >= n
                    {
                        return Ok(Some(body[..n].to_vec()));
                    }
                    break;
                }
                _ => return Ok(None),
            }
        }
        match stream.read(&mut some)? {
            0 if all.is_empty() => return Err(ErrorKind::UnexpectedEof.into()),
            // Without a length it goes on to the end.
            0 => return Ok(all.windows(4).position(|w| w == b"\r\n\r\n").map(|end| all.split_off(end + 4))),
            n => all.extend(&some[..n]),
        }
    }
}

/// Puts the pieces of a body together. `None`: some are missing. `Some(None)`: they are wrong.
#[expect(clippy::option_option, reason = "more to come, wrong, or whole")]
fn chunks(mut body: &[u8]) -> Option<Option<Vec<u8>>> {
    let mut out = Vec::new();
    loop {
        let end = body.windows(2).position(|w| w == b"\r\n")?;
        let line = std::str::from_utf8(&body[..end]).unwrap_or("");
        let Some(n) = usize::from_str_radix(line.split(';').next().unwrap_or("").trim(), 16).ok().filter(|n| *n as u64 <= MOST) else {
            return Some(None);
        };
        if n == 0 {
            return Some(Some(out));
        }
        out.extend(body.get(end + 2..end + 2 + n)?);
        body = body.get(end + 4 + n..)?;
    }
}

/// What a printer says about itself.
#[derive(Debug, PartialEq)]
pub struct Printer {
    pub name: String,
    pub pdf: bool,
    pub raster: bool,
}

pub fn ask(to: &Address) -> Result<Printer, String> {
    let mut r = Request::new(GET_ATTRIBUTES, to);
    for (i, name) in ["printer-name", "printer-make-and-model", "document-format-supported", "printer-is-accepting-jobs"].iter().enumerate() {
        r.add(tag::KEYWORD, if i == 0 { "requested-attributes" } else { "" }, name.as_bytes());
    }
    r.0.push(tag::END);
    let a = send(to, &[&r.0])?;
    let has = |f: &str| a.has("document-format-supported", f);
    let name = a.text("printer-make-and-model").or(a.text("printer-name")).unwrap_or(&to.host);
    Ok(Printer { name: name.into(), pdf: has("application/pdf"), raster: has("image/pwg-raster") })
}

/// What to print, and how.
pub struct Job<'a> {
    pub title: &'a str,
    /// The kind of the document, like `application/pdf`.
    pub format: &'a str,
    pub media: &'a str,
    pub copies: u32,
    pub data: &'a [u8],
}

/// Sends a document. Returns the number that the printer gave it.
pub fn print(to: &Address, job: &Job) -> Result<i32, String> {
    let mut r = Request::new(PRINT_JOB, to);
    // No name may be longer than 255 bytes.
    let mut title = job.title;
    while title.len() > 255 {
        title = &title[..title.char_indices().next_back().map_or(0, |c| c.0)];
    }
    r.add(tag::NAME, "job-name", title.as_bytes());
    r.add(tag::MIME, "document-format", job.format.as_bytes());
    r.0.push(tag::JOB);
    r.add(tag::INTEGER, "copies", &job.copies.clamp(1, 999).to_be_bytes());
    r.add(tag::KEYWORD, "media", job.media.as_bytes());
    r.0.push(tag::END);
    let a = send(to, &[&r.0, job.data])?;
    Ok(a.number("job-id").unwrap_or(0))
}

#[cfg(test)]
pub mod tests {
    use std::net::TcpListener;
    use std::thread::JoinHandle;

    use super::*;

    /// What came to the printer: the head of HTTP, the operation, the values and the document.
    pub struct Got {
        pub head: String,
        pub operation: u16,
        pub values: Vec<(String, String)>,
        pub document: Vec<u8>,
    }

    fn read_request(s: &mut TcpStream) -> Got {
        let mut all = Vec::new();
        let mut some = [0; 65536];
        let end = loop {
            if let Some(e) = all.windows(4).position(|w| w == b"\r\n\r\n") {
                break e + 4;
            }
            let n = s.read(&mut some).unwrap();
            assert!(n > 0);
            all.extend(&some[..n]);
        };
        let head = String::from_utf8(all[..end].to_vec()).unwrap();
        let long: usize = head.lines().find_map(|l| l.strip_prefix("Content-Length: ")).unwrap().parse().unwrap();
        while all.len() < end + long {
            let n = s.read(&mut some).unwrap();
            assert!(n > 0);
            all.extend(&some[..n]);
        }
        let body = &all[end..];
        assert_eq!(&body[..2], [2, 0]);
        // The same reader as for answers finds the values; the document comes after the end sign.
        let mut at = 8;
        while body[at] != tag::END {
            if body[at] < 0x10 {
                at += 1;
                continue;
            }
            for _ in 0..2 {
                at += 2 + usize::from(u16::from_be_bytes([body[at + 1], body[at + 2]]));
            }
            at += 1;
        }
        let values = Answer::read(body).unwrap().all.into_iter().map(|(n, v)| {
            let v = v.iter().map(|v| match v {
                Value::Number(n) => n.to_string(),
                Value::Text(t) => t.clone(),
                Value::Other => String::new(),
            });
            (n, v.collect::<Vec<_>>().join(","))
        });
        Got { head, operation: u16::from_be_bytes([body[2], body[3]]), values: values.collect(), document: body[at + 1..].to_vec() }
    }

    fn answer(status: u16, values: &[(u8, &str, &[u8])]) -> Vec<u8> {
        let mut r = Request(vec![2, 0]);
        r.0.extend(status.to_be_bytes());
        r.0.extend([0, 0, 0, 1, tag::OPERATION]);
        r.add(tag::CHARSET, "attributes-charset", b"utf-8");
        r.0.push(4);
        values.iter().for_each(|(k, n, v)| r.add(*k, n, v));
        r.0.push(tag::END);
        r.0
    }

    /// A printer on this computer that knows some kinds of documents and answers so many requests.
    pub fn printer(formats: &'static [&'static str], requests: usize, status: u16) -> (String, JoinHandle<Vec<Got>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("ipp://{}/ipp/print", l.local_addr().unwrap());
        let run = std::thread::spawn(move || {
            let mut all = Vec::new();
            for _ in 0..requests {
                let (mut s, _) = l.accept().unwrap();
                let got = read_request(&mut s);
                let body = if got.operation == GET_ATTRIBUTES {
                    let mut v: Vec<(u8, &str, &[u8])> = vec![(tag::NAME, "printer-name", b"Test")];
                    v.extend(formats.iter().enumerate().map(|(i, f)| (tag::MIME, if i == 0 { "document-format-supported" } else { "" }, f.as_bytes())));
                    answer(0, &v)
                } else {
                    answer(status, &[(tag::INTEGER, "job-id", &7i32.to_be_bytes()), (tag::ENUM, "job-state", &3i32.to_be_bytes())])
                };
                // One answer in pieces, the other one with its length.
                if got.operation == GET_ATTRIBUTES {
                    let (a, b) = body.split_at(20);
                    s.write_all(b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n").unwrap();
                    for part in [a, b] {
                        s.write_all(format!("{:x}\r\n", part.len()).as_bytes()).unwrap();
                        s.write_all(part).unwrap();
                        s.write_all(b"\r\n").unwrap();
                    }
                    s.write_all(b"0\r\n\r\n").unwrap();
                } else {
                    s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes()).unwrap();
                    s.write_all(&body).unwrap();
                }
                all.push(got);
            }
            all
        });
        (address, run)
    }

    #[test]
    fn addresses_are_read() {
        let of = |t: &str| Address::read(t).map(|a| a.uri()).ok();
        assert_eq!(of("192.168.1.20").as_deref(), Some("ipp://192.168.1.20:631/ipp/print"));
        assert_eq!(of(" ipp://p.local/printers/a ").as_deref(), Some("ipp://p.local:631/printers/a"));
        assert_eq!(of("http://p:8080/").as_deref(), Some("ipp://p:8080/ipp/print"));
        assert_eq!(of("http://p/x").as_deref(), Some("ipp://p:80/x"));
        assert_eq!(of("[fe80::1]:99").as_deref(), Some("ipp://[fe80::1]:99/ipp/print"));
        for bad in ["", "a b", "p:x", "p:0", "fe80::1", "ipps://p", "p/a\r\nHost: x", "p/ก", "p:70000"] {
            assert_eq!(of(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_document_arrives_as_it_was_sent() {
        let (address, run) = printer(&["image/urf", "application/pdf"], 2, 0);
        let to = Address::read(&address).unwrap();
        assert_eq!(ask(&to), Ok(Printer { name: "Test".into(), pdf: true, raster: false }));
        let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let job = Job { title: "งานพิมพ์", format: "application/pdf", media: "iso_a4_210x297mm", copies: 3, data: &data };
        assert_eq!(print(&to, &job), Ok(7));
        let got = run.join().unwrap().remove(1);
        assert!(got.head.starts_with("POST /ipp/print HTTP/1.1\r\n") && got.head.contains("Content-Type: application/ipp\r\n"));
        assert!(got.operation == PRINT_JOB && got.document == data);
        // The first ones have to come in this order (RFC 8011, 4.1.4).
        assert_eq!(got.values[0], ("attributes-charset".into(), "utf-8".into()));
        assert_eq!(got.values[1].0, "attributes-natural-language");
        assert_eq!(got.values[2], ("printer-uri".into(), address));
        let of = |n: &str| got.values.iter().find(|v| v.0 == n).map(|v| v.1.as_str());
        assert_eq!(
            [of("job-name"), of("copies"), of("media"), of("document-format")],
            [Some("งานพิมพ์"), Some("3"), Some("iso_a4_210x297mm"), Some("application/pdf")]
        );
    }

    #[test]
    fn what_goes_wrong_is_told() {
        let (address, run) = printer(&[], 1, 0x040a);
        let job = Job { title: "", format: "a/b", media: "", copies: 1, data: b"x" };
        let e = print(&Address::read(&address).unwrap(), &job).unwrap_err();
        assert!(e.contains("0x040a") && e.contains("kind of document"), "{e}");
        run.join().unwrap();
        // Something else that listens there.
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let to = Address::read(&l.local_addr().unwrap().to_string()).unwrap();
        let run = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            read_request(&mut s);
            s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n").unwrap();
        });
        assert!(ask(&to).unwrap_err().contains("not a printer"));
        run.join().unwrap();
        // Nobody listens any more.
        assert!(ask(&to).is_err());
    }

    #[test]
    fn answers_that_are_cut_off_do_no_harm() {
        let whole = answer(0, &[(tag::MIME, "a", b"x"), (tag::MIME, "", b"y"), (tag::INTEGER, "n", &[0, 0, 0, 5]), (0x13, "z", b"")]);
        let a = Answer::read(&whole).unwrap();
        assert!(a.has("a", "x") && a.has("a", "y") && !a.has("a", "z") && a.number("n") == Some(5));
        for n in 0..whole.len() {
            assert_eq!(Answer::read(&whole[..n]), None);
        }
        assert_eq!(chunks(b"3\r\nabc\r\n0\r\n\r\n"), Some(Some(b"abc".to_vec())));
        assert_eq!(chunks(b"3\r\nab"), None);
        assert_eq!(chunks(b"xyz\r\n"), Some(None));
        assert_eq!(chunks(b"ffffffffffffffff\r\n"), Some(None));
        let mut slow: &[u8] = b"HTTP/1.1 200 OK\r\n\r\nrest";
        assert_eq!(read_answer(&mut slow, &mut Vec::new()).unwrap(), Some(b"rest".to_vec()));
        assert!(read_answer(&mut &b""[..], &mut Vec::new()).is_err());
    }
}
