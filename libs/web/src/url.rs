//! Addresses as the WHATWG URL standard takes them apart, for `URL` and
//! `location` in scripts. Simplified: host names outside ASCII are kept as they
//! are (no punycode) and unusual ways to write IPv4 addresses are not changed.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// Longest address accepted.
const MAX_URL: usize = 2 << 20;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Url {
    /// Without the colon, lower case.
    pub scheme: String,
    pub user: String,
    pub password: String,
    /// `None` for addresses like `mailto:x`.
    pub host: Option<String>,
    /// Empty for the usual port of the scheme.
    pub port: String,
    /// Starts with `/` if there is a host.
    pub path: String,
    /// With their `?` and `#`; empty if missing.
    pub query: String,
    pub fragment: String,
}

fn usual_port(scheme: &str) -> Option<&'static str> {
    Some(match scheme {
        "http" | "ws" => "80",
        "https" | "wss" => "443",
        "ftp" => "21",
        "file" => "",
        _ => return None,
    })
}

/// Percent-encode what is not printable ASCII or stands in `also`.
fn encode(s: &str, also: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii_graphic() && !also.contains(c) || c == ' ' && !also.contains(' ') {
            out.push(c);
        } else {
            c.encode_utf8(&mut [0; 4]).bytes().for_each(|b| out.push_str(&format!("%{b:02X}")));
        }
    }
    out
}

fn split_scheme(s: &str) -> Option<(String, &str)> {
    let (a, b) = s.split_once(':')?;
    let ok = a.starts_with(|c: char| c.is_ascii_alphabetic()) && a.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    ok.then(|| (a.to_ascii_lowercase(), b))
}

/// Resolve `.` and `..`, starting from the folder of `base` for relative paths.
fn join(base: &str, path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    if !path.starts_with('/') {
        out.extend(base.split('/').skip(1));
        out.pop();
    }
    let path = path.strip_prefix('/').unwrap_or(path);
    let mut parts = path.split('/').peekable();
    while let Some(p) = parts.next() {
        let last = parts.peek().is_none();
        let dots = p.to_ascii_lowercase().replace("%2e", ".");
        if dots == ".." {
            out.pop();
        } else if dots != "." {
            out.push(p);
            continue;
        }
        if last {
            out.push("");
        }
    }
    format!("/{}", out.join("/"))
}

impl Url {
    pub fn parse(input: &str, base: Option<&Url>) -> Option<Url> {
        if input.len() > MAX_URL {
            return None;
        }
        let input: String = input.trim_matches(|c: char| c <= ' ').chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect();
        let (rest, fragment) = match input.split_once('#') {
            Some((a, b)) => (a, format!("#{}", encode(b, " \"<>`"))),
            None => (input.as_str(), String::new()),
        };
        let fragment = if fragment == "#" { String::new() } else { fragment };
        let mut u = Url { fragment, ..Url::default() };
        let mut rest = rest;
        match split_scheme(rest) {
            Some((s, r)) => {
                let special = usual_port(&s).is_some();
                rest = r;
                u.scheme = s;
                let slashes = r.starts_with('/') || special && r.starts_with('\\');
                if special && !slashes && base.is_some_and(|b| b.scheme == u.scheme) {
                    // `http:page` is relative to a base of the same scheme.
                } else if !special && !slashes {
                    let (path, query) = split_query(rest, special);
                    u.path = encode(path, "");
                    u.query = query;
                    return Some(u);
                } else {
                    let after = if special && u.scheme != "file" { Some(r.trim_start_matches(['/', '\\'])) } else { r.strip_prefix("//") };
                    let r = match after {
                        Some(r) => u.authority(r)?,
                        None => {
                            // `file:/x` and `scheme:/x` name no host.
                            u.host = special.then(String::new);
                            r
                        }
                    };
                    u.finish(r, special);
                    return Some(u);
                }
            }
            None => u.scheme = base?.scheme.clone(),
        }
        let base = base?;
        let special = usual_port(&u.scheme).is_some();
        let slash = |c: char| c == '/' || special && c == '\\';
        if base.host.is_none() && !base.path.starts_with('/') {
            // Only a fragment can follow an address without folders.
            return rest.is_empty().then(|| Url { fragment: u.fragment, ..base.clone() });
        }
        let mut c = rest.chars();
        if c.next().is_some_and(slash) && c.next().is_some_and(slash) {
            let r = u.authority(&rest[2..])?;
            u.finish(r, special);
            return Some(u);
        }
        u = Url { fragment: u.fragment, query: String::new(), path: String::new(), ..base.clone() };
        let (path, query) = split_query(rest, special);
        u.query = if rest.is_empty() { base.query.clone() } else { query };
        u.path = if path.is_empty() { base.path.clone() } else { join(&base.path, &clean_path(path, special)) };
        Some(u)
    }

    /// Read `user:password@host:port`; what follows.
    fn authority<'a>(&mut self, s: &'a str) -> Option<&'a str> {
        let special = usual_port(&self.scheme).is_some();
        let end = s.find(|c| matches!(c, '/' | '?') || special && c == '\\').unwrap_or(s.len());
        let (mut host, rest) = s.split_at(end);
        if let Some((who, h)) = host.rsplit_once('@') {
            host = h;
            let (user, pass) = who.split_once(':').unwrap_or((who, ""));
            let also = " \"#<>?`{}/:;=@[\\]^|";
            self.user = encode(user, also);
            self.password = encode(pass, also);
        }
        let colon = host.rfind(':').filter(|&i| !host[i..].contains(']'));
        if let Some(i) = colon {
            let port = &host[i + 1..];
            if !port.is_empty() {
                let n = port.parse::<u16>().ok().filter(|_| port.bytes().all(|b| b.is_ascii_digit()))?;
                self.port = n.to_string();
            }
            host = &host[..i];
        }
        let bad = |c: char| c <= ' ' || matches!(c, '<' | '>' | '^' | '|' | '%' | '\\' | '"' | '`' | '{' | '}' | '\x7f');
        if host.contains(bad) || !host.starts_with('[') && host.contains([':', '[', ']']) {
            return None;
        }
        if host.is_empty() && special && self.scheme != "file" {
            return None;
        }
        if usual_port(&self.scheme) == Some(self.port.as_str()) {
            self.port.clear();
        }
        self.host = Some(host.to_lowercase());
        Some(rest)
    }
    fn finish(&mut self, rest: &str, special: bool) {
        let (path, query) = split_query(rest, special);
        self.query = query;
        self.path = if path.is_empty() && !special { String::new() } else { join("/", &clean_path(path, special)) };
    }

    pub fn protocol(&self) -> String {
        format!("{}:", self.scheme)
    }
    pub fn host_port(&self) -> String {
        let host = self.host.as_deref().unwrap_or("");
        if self.port.is_empty() { String::from(host) } else { format!("{host}:{}", self.port) }
    }
    /// What the same-origin policy compares; `null` for addresses without one.
    pub fn origin(&self) -> String {
        match self.scheme.as_str() {
            "http" | "https" | "ws" | "wss" | "ftp" => format!("{}://{}", self.scheme, self.host_port()),
            _ => String::from("null"),
        }
    }
}

fn split_query(s: &str, special: bool) -> (&str, String) {
    match s.split_once('?') {
        Some((p, q)) if !q.is_empty() => (p, format!("?{}", encode(q, if special { " \"<>'" } else { " \"<>" }))),
        Some((p, _)) => (p, String::new()),
        None => (s, String::new()),
    }
}
fn clean_path(p: &str, special: bool) -> String {
    let p = encode(p, " \"<>`{}^");
    if special { p.replace('\\', "/") } else { p }
}

impl core::fmt::Display for Url {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}:", self.scheme)?;
        if self.host.is_some() {
            f.write_str("//")?;
            if !self.user.is_empty() || !self.password.is_empty() {
                f.write_str(&self.user)?;
                if !self.password.is_empty() {
                    write!(f, ":{}", self.password)?;
                }
                f.write_str("@")?;
            }
            f.write_str(&self.host_port())?;
        }
        write!(f, "{}{}{}", self.path, self.query, self.fragment)
    }
}

/// `input` as an absolute address, if it is one or `base` makes it one.
pub fn resolve(base: &str, input: &str) -> Option<String> {
    Url::parse(input, Url::parse(base, None).as_ref()).map(|u| u.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_like_in_browsers() {
        let base = "http://a.test/b/c/d;p?q";
        // From RFC 3986, section 5.4, as the URL standard resolves them.
        for (i, want) in [
            ("g", "http://a.test/b/c/g"),
            ("./g", "http://a.test/b/c/g"),
            ("g/", "http://a.test/b/c/g/"),
            ("/g", "http://a.test/g"),
            ("//g", "http://g/"),
            ("?y", "http://a.test/b/c/d;p?y"),
            ("g?y#s", "http://a.test/b/c/g?y#s"),
            ("#s", "http://a.test/b/c/d;p?q#s"),
            ("", "http://a.test/b/c/d;p?q"),
            (".", "http://a.test/b/c/"),
            ("..", "http://a.test/b/"),
            ("../../../g", "http://a.test/g"),
            ("g;x=1/../y", "http://a.test/b/c/y"),
            ("http:g", "http://a.test/b/c/g"),
            ("mailto:a@b.c", "mailto:a@b.c"),
            ("HTTPS://User:Pa ss@EXAMPLE.com:443/a b?x=ก#é", "https://User:Pa%20ss@example.com/a%20b?x=%E0%B8%81#%C3%A9"),
            ("http://h:8080", "http://h:8080/"),
            ("http:\\\\h\\p", "http://h/p"),
            ("  /x\n/y ", "http://a.test/x/y"),
            ("file:///C:/a/../b", "file:///C:/b"),
            ("file:/ก", "file:///%E0%B8%81"),
            ("data:text/plain,a b?c", "data:text/plain,a b?c"),
            ("http://[::1]:81/", "http://[::1]:81/"),
        ] {
            assert_eq!(resolve(base, i).as_deref(), Some(want), "{i}");
        }
        for bad in ["http://", "http://a b/", "http://h:99999/", "http://h:+1/", "http://h:x/", "//"] {
            assert_eq!(resolve(base, bad), None, "{bad}");
        }
        assert_eq!(resolve("about:blank", "x"), None);
        assert_eq!(resolve("about:blank", "#x").as_deref(), Some("about:blank#x"));
        assert_eq!(Url::parse("http://h:80/", None).unwrap().origin(), "http://h");
    }
}
