//! Addresses: parsing, joining and what belongs to the same site.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

use crate::net;

/// The parts of an `http(s)://` URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Url {
    pub https: bool,
    /// Lower-case host name or IPv4 address.
    pub host: String,
    pub port: u16,
    /// Path and query, starting with `/` (the fragment is dropped).
    pub path: String,
}

impl Url {
    /// Parse an absolute URL. A URL without a scheme is taken as `http://`.
    ///
    /// As in the WHATWG URL standard, tabs and line breaks are removed (an
    /// `href` attribute may be split over lines), and spaces, other control
    /// characters and non-ASCII characters in the path are percent-encoded.
    /// The path goes into the request line as it is, so a raw space or CRLF
    /// would end the line early and let the rest be read as more headers.
    pub fn parse(s: &str) -> Option<Url> {
        let s = clean(s);
        let s = s.as_str();
        let (https, rest) = if let Some(r) = strip_prefix_ci(s, "https://") {
            (true, r)
        } else if let Some(r) = strip_prefix_ci(s, "http://") {
            (false, r)
        } else if s.find("://").is_some_and(|i| scheme(s) == Some(&s[..i])) {
            return None;
        } else {
            (false, s)
        };
        let end = rest.find(['/', '?']).unwrap_or(rest.len());
        let (authority, path) = rest.split_at(end);
        // Drop any "user:password@".
        let hostport = authority.rsplit('@').next().unwrap_or("");
        let default = if https { 443 } else { 80 };
        // `host`, `host:port`, `[v6]` or `[v6]:port`.
        let port_of = |p: Option<&str>| match p {
            None | Some("") => Some(default),
            Some(p) => p.parse().ok(),
        };
        let (host, port) = if let Some((h, rest)) = hostport.strip_prefix('[').and_then(|h| h.split_once(']')) {
            net::parse_ip6(h)?;
            (h, port_of(rest.strip_prefix(':'))?)
        } else {
            let (h, p) = match hostport.rfind(':') {
                Some(i) => (&hostport[..i], Some(&hostport[i + 1..])),
                None => (hostport, None),
            };
            if h.is_empty() || !h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_') {
                return None;
            }
            (h, port_of(p)?)
        };
        let (path, query) = path.find('?').map_or((path, ""), |i| path.split_at(i));
        let path = format!("{}{}", without_dots(&encode_path(path)), encode_path(query));
        Some(Url { https, host: host.to_ascii_lowercase(), port, path })
    }

    fn default_port(&self) -> bool {
        self.port == if self.https { 443 } else { 80 }
    }

    /// `host` or `host:port` (as sent in the `Host` header).
    pub fn authority(&self) -> String {
        let host = if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        if self.default_port() { host } else { format!("{}:{}", host, self.port) }
    }

    /// `https://host:port`, without a path.
    pub fn origin(&self) -> String {
        format!("{}://{}", if self.https { "https" } else { "http" }, self.authority())
    }

    pub fn same_origin(&self, other: &Url) -> bool {
        self.https == other.https && self.host == other.host && self.port == other.port
    }

    /// The path without the query.
    pub fn path_only(&self) -> &str {
        self.path.split('?').next().unwrap_or("/")
    }

    /// Resolve a link or `Location` value against this URL. `None` if it is not for HTTP.
    pub fn join(&self, href: &str) -> Option<Url> {
        let href = clean(href);
        let href = href.as_str();
        if let Some(s) = scheme(href) {
            let web = s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https");
            return if web { Url::parse(href) } else { None };
        }
        if href.starts_with("//") {
            return Url::parse(&format!("{}:{href}", if self.https { "https" } else { "http" }));
        }
        let path = if href.is_empty() {
            self.path.clone()
        } else if href.starts_with('/') {
            href.to_string()
        } else if href.starts_with('?') {
            format!("{}{href}", self.path_only())
        } else {
            let base = self.path_only();
            format!("{}{href}", &base[..base.rfind('/').map_or(0, |i| i + 1)])
        };
        Url::parse(&format!("{}{path}", self.origin()))
    }
}

impl fmt::Display for Url {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.origin(), self.path)
    }
}

/// Without line breaks, tabs and the fragment, and with `\` as `/` before the query: browsers read
/// `http://good.example\@other.example` as an address of the first, so this must not see the second.
fn clean(s: &str) -> String {
    let mut query = false;
    s.trim()
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .take_while(|c| *c != '#')
        .map(|c| {
            query |= c == '?';
            if c == '\\' && !query { '/' } else { c }
        })
        .collect()
}

/// The scheme an address begins with, without the colon.
fn scheme(s: &str) -> Option<&str> {
    let name = s.split_once(':')?.0;
    let good = name.starts_with(|c: char| c.is_ascii_alphabetic()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'));
    good.then_some(name)
}

/// The path without `.` and `..` (RFC 3986, 5.2.4); never above the root.
fn without_dots(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut parts = path.split('/').skip(1).peekable();
    while let Some(p) = parts.next() {
        let last = parts.peek().is_none();
        let plain = p.to_ascii_lowercase().replace("%2e", ".");
        match plain.as_str() {
            "." | ".." => {
                if plain == ".." {
                    out.pop();
                }
                if last {
                    out.push("");
                }
            }
            _ => out.push(p),
        }
    }
    format!("/{}", out.join("/"))
}

/// `path` with every byte that may not appear in a request line (controls,
/// space, DEL, non-ASCII) percent-encoded; `%` sequences already there are kept.
fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for &b in path.as_bytes() {
        if b <= b' ' || b >= 0x7f {
            out.push_str(&format!("%{b:02X}"));
        } else {
            out.push(b as char);
        }
    }
    out
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    (s.len() >= prefix.len() && s.is_char_boundary(prefix.len()) && s[..prefix.len()].eq_ignore_ascii_case(prefix)).then(|| &s[prefix.len()..])
}

/// Names below which anybody can get one, per country. The real list (publicsuffix.org) has
/// thousands; these are the usual ones, and [`GENERIC`] holds for the other countries.
const SECOND: [(&str, &str); 30] = [
    ("ar", "com edu gob gov int mil net org"),
    ("at", "ac co gv or"),
    ("au", "asn com edu gov id net org"),
    ("bd", "ac com edu gov net org"),
    ("br", "art blog com edu eco gov ind jus mil net org"),
    ("cn", "ac com edu gov mil net org"),
    ("es", "com edu gob nom org"),
    ("fr", "asso com gouv nom prd tm"),
    ("hk", "com edu gov idv net org"),
    ("hu", "co info org priv"),
    ("id", "ac biz co desa go mil my net or ponpes sch web"),
    ("il", "ac co gov idf k12 muni net org"),
    ("in", "ac co edu firm gen gov ind mil net nic org res"),
    ("jp", "ac ad co ed go gr lg ne or"),
    ("ke", "ac co go info me mobi ne or sc"),
    ("kr", "ac co es go hs kg mil ms ne or pe re sc"),
    ("mx", "com edu gob net org"),
    ("my", "com edu gov mil name net org"),
    ("nz", "ac co cri geek gen govt health iwi kiwi maori mil net org school"),
    ("pl", "com edu gov info net org waw"),
    ("ru", "ac com edu gov int mil msk net org pp spb"),
    ("sg", "com edu gov net org per"),
    ("th", "ac co go in mi net or"),
    ("tr", "av bbs bel biz com dr edu gen gov info k12 mil name net org pol tel tv web"),
    ("tw", "club com ebiz edu game gov idv mil net org"),
    ("ua", "com edu gov in net org"),
    ("uk", "ac co gov ltd me net nhs org plc police sch"),
    ("vn", "ac biz com edu gov health info int name net org pro"),
    ("za", "ac co edu gov law mil net nom org school web"),
    ("de", ""),
];
const GENERIC: &str = "ac co com edu gob gov mil net org";
/// Services that give everybody a name of their own.
const HOSTING: &str = "github.io gitlab.io pages.dev workers.dev vercel.app netlify.app herokuapp.com blogspot.com web.app \
    firebaseapp.com azurewebsites.net cloudfront.net s3.amazonaws.com appspot.com fly.dev onrender.com glitch.me surge.sh ngrok.io \
    ngrok-free.app trycloudflare.com repl.co wordpress.com";

/// Whether anybody can get names below `host`, so that no cookie may be for all of them.
pub(super) fn is_public_suffix(host: &str) -> bool {
    let Some((rest, top)) = host.rsplit_once('.') else { return true };
    if HOSTING.split_whitespace().any(|h| h == host) {
        return true;
    }
    let known = SECOND.iter().find(|s| s.0 == top).map_or(GENERIC, |s| s.1);
    top.len() == 2 && known.split(' ').any(|s| s == rest)
}

/// The part of a host name that one owner has: `example.co.th` of `www.example.co.th`.
pub(super) fn site(host: &str) -> &str {
    if net::Addr::parse(host).is_some() {
        return host;
    }
    let (mut from, mut found) = (0, host);
    while !is_public_suffix(&host[from..]) {
        found = &host[from..];
        match host[from..].find('.') {
            Some(i) => from += i + 1,
            None => break,
        }
    }
    found
}
