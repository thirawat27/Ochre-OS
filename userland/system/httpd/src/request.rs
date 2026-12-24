//! Reads requests. They come from anybody, so what is not clearly right is refused.

/// Longest head of a request: its line and all of its headers.
pub const MOST_HEAD: usize = 8 * 1024;
const MOST_TARGET: usize = 2048;
const MOST_HEADERS: usize = 64;

/// The number of an answer that refuses a request.
pub type Status = u16;

#[derive(Debug, PartialEq, Eq)]
pub struct Request {
    pub head_only: bool,
    /// The names between the slashes, decoded. None is empty, hidden or has a slash in it.
    pub path: Vec<String>,
    /// The path ends with a slash: a folder is meant.
    pub folder: bool,
    /// The connection may be used again.
    pub keep: bool,
    pub since: Option<String>,
    pub range: Option<String>,
}

/// The request at the beginning of `input` and how long it is, or `None` if it is not all there.
pub fn read(input: &[u8]) -> Result<Option<(Request, usize)>, Status> {
    // Some clients end the request before with one line end too many.
    let skip = input.chunks(2).take_while(|c| *c == b"\r\n").count() * 2;
    let rest = &input[skip..];
    let Some(end) = rest.windows(4).position(|w| w == b"\r\n\r\n").filter(|e| *e <= MOST_HEAD) else {
        return match input.len() > MOST_HEAD {
            true if rest.contains(&b'\n') => Err(431),
            true => Err(414),
            false => Ok(None),
        };
    };
    let head = std::str::from_utf8(&rest[..end]).map_err(|_| 400u16)?;
    Ok(Some((parse(head)?, skip + end + 4)))
}

fn parse(head: &str) -> Result<Request, Status> {
    let mut lines = head.split("\r\n");
    let mut words = lines.next().unwrap_or("").split(' ');
    let (Some(method), Some(target), Some(version), None) = (words.next(), words.next(), words.next(), words.next()) else { return Err(400) };
    if method.is_empty() || !method.bytes().all(is_token) {
        return Err(400);
    }
    let newer = match version {
        "HTTP/1.1" => true,
        "HTTP/1.0" => false,
        v if v.starts_with("HTTP/") => return Err(505),
        _ => return Err(400),
    };
    if target.len() > MOST_TARGET {
        return Err(414);
    }
    let (mut hosts, mut keep, mut body) = (0, newer, false);
    let (mut since, mut range, mut if_range) = (None, None, false);
    for (i, line) in lines.enumerate() {
        if i == MOST_HEADERS {
            return Err(431);
        }
        let (name, value) = line.split_once(':').ok_or(400u16)?;
        let value = value.trim_matches([' ', '\t']);
        if name.is_empty() || !name.bytes().all(is_token) || value.chars().any(|c| c.is_control() && c != '\t') {
            return Err(400);
        }
        match name.to_ascii_lowercase().as_str() {
            "host" => hosts += 1,
            "connection" => {
                for word in value.split(',').map(str::trim) {
                    if word.eq_ignore_ascii_case("close") {
                        keep = false;
                        // It wins over anything that follows.
                        body = true;
                    } else if word.eq_ignore_ascii_case("keep-alive") {
                        keep = true;
                    }
                }
            }
            "transfer-encoding" => body = true,
            "content-length" if value != "0" => body = true,
            "if-modified-since" => since = Some(value.to_owned()),
            "range" => range = Some(value.to_owned()),
            "if-range" => if_range = true,
            _ => {}
        }
    }
    if hosts > 1 || (newer && hosts == 0) {
        return Err(400);
    }
    let head_only = match method {
        "GET" => false,
        "HEAD" => true,
        _ => return Err(405),
    };
    let (path, folder) = path(target)?;
    // Nothing here has a use for a body. It is not read, so nothing after it can be either.
    Ok(Request { head_only, path, folder, keep: keep && !body, since, range: range.filter(|_| !if_range) })
}

fn is_token(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

/// The names in a path, and whether it ends with a slash. Decoded once, before it is taken apart, so
/// that no way of writing dots or slashes gets around the checks.
fn path(target: &str) -> Result<(Vec<String>, bool), Status> {
    let target = match target.strip_prefix("http://") {
        Some(rest) => rest.find('/').map_or("/", |i| &rest[i..]),
        None => target,
    };
    let target = target.split('?').next().unwrap_or("");
    if !target.starts_with('/') {
        return Err(400);
    }
    let mut plain = Vec::with_capacity(target.len());
    let mut bytes = target.bytes();
    while let Some(b) = bytes.next() {
        let b = if b == b'%' {
            let mut digit = || bytes.next().and_then(|d| (d as char).to_digit(16)).ok_or(400u16);
            let b = (digit()? * 16 + digit()?) as u8;
            if b == b'/' {
                return Err(400);
            }
            b
        } else {
            b
        };
        if b < b' ' || b == 0x7f || b == b'\\' {
            return Err(400);
        }
        plain.push(b);
    }
    let plain = String::from_utf8(plain).map_err(|_| 400u16)?;
    let mut names: Vec<String> = plain[1..].split('/').map(String::from).collect();
    let folder = names.last().is_some_and(String::is_empty);
    if folder {
        names.pop();
    }
    match names.iter().find(|n| n.is_empty() || n.starts_with('.')) {
        Some(n) if n == "." || n == ".." => Err(400),
        // Hidden files are not told apart from ones that do not exist.
        Some(_) => Err(404),
        None => Ok((names, folder)),
    }
}

/// The part of a file of `size` bytes that a `Range` header asks for: first byte and length.
/// `Ok(None)` is all of it: a header that is not understood, or wants several parts, does not count.
pub fn range(header: &str, size: u64) -> Result<Option<(u64, u64)>, Status> {
    let number = |s: &str| (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().unwrap_or(u64::MAX));
    let Some((first, last)) = header.strip_prefix("bytes=").and_then(|r| r.split_once('-')) else { return Ok(None) };
    let (from, to) = match (number(first), number(last)) {
        (Some(from), Some(to)) if from <= to => (from, to),
        (Some(from), None) if last.is_empty() => (from, u64::MAX),
        (None, Some(n)) if first.is_empty() => (if n == 0 { size } else { size.saturating_sub(n) }, u64::MAX),
        _ => return Ok(None),
    };
    if from >= size {
        return Err(416);
    }
    Ok(Some((from, to.min(size - 1) - from + 1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(target: &str) -> Result<(Vec<String>, bool), Status> {
        read(format!("GET {target} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes()).map(|r| r.map(|(r, _)| (r.path, r.folder)).unwrap())
    }

    fn with(headers: &str) -> Result<Request, Status> {
        read(format!("GET / HTTP/1.1\r\n{headers}\r\n").as_bytes()).map(|r| r.unwrap().0)
    }

    #[test]
    fn an_ordinary_request() {
        let text = b"GET /a%20b/c.html?x=/../y HTTP/1.1\r\nHost: ochre\r\nIf-Modified-Since: then\r\nrange:bytes=0-1\r\n\r\nGET /next";
        let (r, used) = read(text).unwrap().unwrap();
        assert_eq!(&text[used..], b"GET /next");
        assert!(r.keep && !r.head_only && !r.folder && r.path == ["a b", "c.html"]);
        assert_eq!((r.since.as_deref(), r.range.as_deref()), (Some("then"), Some("bytes=0-1")));
        assert!(read(b"\r\nHEAD / HTTP/1.0\r\n\r\n").unwrap().is_some_and(|(r, n)| r.head_only && !r.keep && r.folder && n == 21));
    }

    #[test]
    fn it_comes_in_pieces() {
        let text = b"GET / HTTP/1.1\r\nHost: x\r\n\r\n";
        for n in 0..text.len() {
            assert_eq!(read(&text[..n]), Ok(None), "{n}");
        }
        assert!(read(text).unwrap().is_some());
    }

    #[test]
    fn no_way_out_of_the_folder() {
        for bad in [
            "/..",
            "/../x",
            "/a/../b",
            "/a/..",
            "/%2e%2e/x",
            "/.%2E/",
            "/a/./b",
            "/%2e",
            "/a%2fb",
            "/..%2f..%2fx",
            "/a%5c..",
            "/a\\b",
            "/%00",
            "/a%0d%0ab",
            "/%7f",
        ] {
            assert_eq!(get(bad), Err(400), "{bad}");
        }
        // Decoded once and not again.
        assert_eq!(get("/%252e%252e/x"), Ok((vec!["%2e%2e".into(), "x".into()], false)));
        for hidden in ["/.git/config", "/a/.passwd", "/%2ehidden", "/...", "//etc/passwd", "/a//b"] {
            assert_eq!(get(hidden), Err(404), "{hidden}");
        }
        for wrong in ["*", "x", "/%", "/%g0", "/%4", "/%ff", "ftp://x/", "http:/x"] {
            assert_eq!(get(wrong), Err(400), "{wrong}");
        }
        assert_eq!(get("http://ochre/a/"), Ok((vec!["a".into()], true)));
        assert_eq!(get("http://ochre"), Ok((vec![], true)));
        assert_eq!(get("/%E0%B8%81"), Ok((vec!["ก".into()], false)));
    }

    #[test]
    fn wrong_requests() {
        let status = |s: &str| read(s.as_bytes()).unwrap_err();
        for bad in [
            "GET /\r\n\r\n",
            "GET  / HTTP/1.1\r\n\r\n",
            "/ HTTP/1.1\r\n\r\n",
            "GET / HTTP/1.1 x\r\n\r\n",
            "G(T / HTTP/1.0\r\n\r\n",
            "GET / SPDY\r\n\r\n",
            "\0\0\r\n\r\n",
            "GET / HTTP/1.0\nHost: x\r\n\r\n",
        ] {
            assert_eq!(status(bad), 400, "{bad:?}");
        }
        assert_eq!(status("GET / HTTP/2.0\r\n\r\n"), 505);
        assert_eq!(status("POST / HTTP/1.0\r\n\r\n"), 405);
        assert_eq!(read(b"GET /\xff HTTP/1.0\r\n\r\n"), Err(400));
        for bad in
            ["", "Host: a\r\nHost: b\r\n", "Host : a\r\n", "Host: a\r\n more\r\n", "Host: a\r\nnothing\r\n", "Host: a\r\n: x\r\n", "Host: a\r\nX: a\nb\r\n"]
        {
            assert_eq!(with(bad), Err(400), "{bad:?}");
        }
    }

    #[test]
    fn limits() {
        assert_eq!(read(&[b'a'; MOST_HEAD + 1]), Err(414));
        let long = format!("GET / HTTP/1.1\r\nHost: x\r\nX: {}", "y".repeat(MOST_HEAD));
        assert_eq!(read(long.as_bytes()), Err(431));
        assert_eq!(read(format!("{long}\r\n\r\n").as_bytes()), Err(431));
        assert_eq!(get(&format!("/{}", "a".repeat(MOST_TARGET))), Err(414));
        assert_eq!(with(&format!("Host: x\r\n{}", "A: b\r\n".repeat(MOST_HEADERS))), Err(431));
        assert_eq!(read("\r\n".repeat(MOST_HEAD).as_bytes()), Err(414));
    }

    #[test]
    fn how_long_a_connection_stays() {
        let keep = |h: &str| with(&format!("Host: x\r\n{h}\r\n")).unwrap().keep;
        assert!(keep("A: b") && keep("Content-Length: 0") && keep("Connection: Keep-Alive"));
        for no in ["Connection: close", "Connection: x, Close", "Connection: close, keep-alive", "Content-Length: 5", "Transfer-Encoding: chunked"] {
            assert!(!keep(no), "{no}");
        }
        assert!(read(b"GET / HTTP/1.0\r\nConnection: keep-alive\r\n\r\n").unwrap().unwrap().0.keep);
    }

    #[test]
    fn parts_of_files() {
        assert_eq!(range("bytes=0-0", 10), Ok(Some((0, 1))));
        assert_eq!(range("bytes=2-", 10), Ok(Some((2, 8))));
        assert_eq!(range("bytes=-3", 10), Ok(Some((7, 3))));
        assert_eq!(range("bytes=-30", 10), Ok(Some((0, 10))));
        assert_eq!(range("bytes=5-99999999999999999999999", 10), Ok(Some((5, 5))));
        for none in ["bytes=10-", "bytes=-0", "bytes=99999999999999999999999-"] {
            assert_eq!(range(none, 10), Err(416), "{none}");
        }
        assert_eq!(range("bytes=0-", 0), Err(416));
        for odd in ["", "bytes", "bytes=", "bytes=-", "bytes=5-2", "bytes=a-b", "bytes=0-1,3-4", "lines=0-1", "bytes=+1-2", "bytes=1-x"] {
            assert_eq!(range(odd, 10), Ok(None), "{odd}");
        }
        assert!(with("Host: x\r\nRange: bytes=0-1\r\nIf-Range: x\r\n").unwrap().range.is_none());
    }
}
