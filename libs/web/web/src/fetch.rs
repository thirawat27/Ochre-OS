//! What scripts may ask servers for: the rules of the Fetch standard about
//! origins (CORS), credentials, redirects and headers.
//!
//! [`run`] follows one request to its end. How a message is sent is up to the
//! embedding program, which calls it on a thread that may wait.

use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::url::Url;

/// Largest body of a request and of an answer.
pub const MAX_BODY: usize = 16 << 20;
pub const MAX_ANSWER: usize = 32 << 20;
const MAX_REDIRECTS: usize = 20;
/// Most bytes of headers that a script may send.
const MAX_HEADERS: usize = 64 << 10;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Cors,
    SameOrigin,
    NoCors,
}

/// When cookies go with a request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Credentials {
    #[default]
    SameOrigin,
    Include,
    Omit,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Redirect {
    #[default]
    Follow,
    Error,
    Manual,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cache {
    #[default]
    Default,
    /// Ask the server whether what is kept is still good.
    Check,
    Off,
}

/// A request of a script.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Request {
    /// Names it for the answer.
    pub id: u64,
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub mode: Mode,
    pub credentials: Credentials,
    pub redirect: Redirect,
    pub cache: Cache,
}

/// One message to a server. Redirects are not to be followed.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Whether cookies are sent and kept.
    pub cookies: bool,
    pub cache: Cache,
    /// Most bytes to read.
    pub limit: usize,
}

/// What a server said.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    pub status: u32,
    pub reason: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// What the script gets to see.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Response {
    /// `basic`, `cors`, `opaque` or `opaqueredirect`.
    pub kind: &'static str,
    pub url: String,
    pub redirected: bool,
    pub status: u32,
    pub reason: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

pub fn is_token(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// Headers that only the browser itself may write.
pub fn is_forbidden_header(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("proxy-")
        || n.starts_with("sec-")
        || matches!(
            n.as_str(),
            "accept-charset"
                | "accept-encoding"
                | "access-control-request-headers"
                | "access-control-request-method"
                | "connection"
                | "content-length"
                | "cookie"
                | "cookie2"
                | "date"
                | "dnt"
                | "expect"
                | "host"
                | "keep-alive"
                | "origin"
                | "referer"
                | "set-cookie"
                | "te"
                | "trailer"
                | "transfer-encoding"
                | "upgrade"
                | "via"
                | "x-http-method"
                | "x-http-method-override"
                | "x-method-override"
        )
}

/// Headers that a page of another site may send without asking first, as a form could.
fn is_simple_header(name: &str, value: &str) -> bool {
    let plain = |v: &str| !v.bytes().any(|b| b < 0x20 && b != b'\t' || b"\"():<>?@[\\]{}\x7f".contains(&b));
    value.len() <= 128
        && match name.to_ascii_lowercase().as_str() {
            "accept" => plain(value),
            "accept-language" | "content-language" => value.bytes().all(|b| b.is_ascii_alphanumeric() || b" *,-.;=".contains(&b)),
            "content-type" => {
                let kind = value.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
                plain(value) && matches!(kind.as_str(), "application/x-www-form-urlencoded" | "multipart/form-data" | "text/plain")
            }
            _ => false,
        }
}

fn is_simple_method(m: &str) -> bool {
    matches!(m, "GET" | "HEAD" | "POST")
}

fn find<'a>(h: &'a [(String, String)], name: &str) -> Option<&'a str> {
    h.iter().find(|x| x.0.eq_ignore_ascii_case(name)).map(|x| x.1.trim())
}

/// Every entry of the comma-separated lists called `name`.
fn listed<'a>(h: &'a [(String, String)], name: &'a str) -> impl Iterator<Item = &'a str> {
    h.iter().filter(move |x| x.0.eq_ignore_ascii_case(name)).flat_map(|x| x.1.split(',')).map(str::trim).filter(|s| !s.is_empty())
}

/// Whether the server lets a page of `origin` read its answer.
fn check(a: &Answer, origin: &str, cookies: bool) -> Result<(), String> {
    let all: Vec<&str> = a.headers.iter().filter(|h| h.0.eq_ignore_ascii_case("access-control-allow-origin")).map(|h| h.1.trim()).collect();
    match all.as_slice() {
        ["*"] if !cookies => Ok(()),
        [o] if *o == origin => {
            if cookies && find(&a.headers, "access-control-allow-credentials") != Some("true") {
                return Err("the server does not allow requests with credentials (CORS)".into());
            }
            Ok(())
        }
        [] => Err("the server does not allow other sites to read this (CORS)".into()),
        _ => Err(format!("the server does not allow {origin} to read this (CORS)")),
    }
}

/// Ask whether a request that a form could not send is welcome.
fn ask_first(r: &Request, url: &str, origin: &str, cookies: bool, send: &mut dyn FnMut(&Message) -> Result<Answer, String>) -> Result<(), String> {
    let unusual: BTreeSet<String> = r.headers.iter().filter(|h| !is_simple_header(&h.0, &h.1)).map(|h| h.0.to_ascii_lowercase()).collect();
    if is_simple_method(&r.method) && unusual.is_empty() {
        return Ok(());
    }
    let mut headers = alloc::vec![
        ("Accept".to_string(), "*/*".to_string()),
        ("Origin".to_string(), origin.to_string()),
        ("Access-Control-Request-Method".to_string(), r.method.clone()),
    ];
    if !unusual.is_empty() {
        headers.push(("Access-Control-Request-Headers".into(), unusual.iter().map(String::as_str).collect::<Vec<_>>().join(",")));
    }
    let q = Message { method: "OPTIONS".into(), url: url.into(), headers, body: Vec::new(), cookies: false, cache: Cache::Off, limit: 64 << 10 };
    let a = send(&q)?;
    check(&a, origin, cookies)?;
    if !(200..300).contains(&a.status) {
        return Err(format!("the server answered {} when asked for permission (CORS)", a.status));
    }
    let any = |name: &'static str| !cookies && listed(&a.headers, name).any(|x| x == "*");
    if !is_simple_method(&r.method) && !any("access-control-allow-methods") && !listed(&a.headers, "access-control-allow-methods").any(|m| m == r.method) {
        return Err(format!("the server does not allow {} from other sites (CORS)", r.method));
    }
    let all = any("access-control-allow-headers");
    let refused =
        unusual.iter().find(|h| !(all && *h != "authorization") && !listed(&a.headers, "access-control-allow-headers").any(|x| x.eq_ignore_ascii_case(h)));
    match refused {
        Some(h) => Err(format!("the server does not allow the header {h} from other sites (CORS)")),
        None => Ok(()),
    }
}

/// The headers of another site's answer that scripts may see.
fn exposed(headers: Vec<(String, String)>, cookies: bool) -> Vec<(String, String)> {
    const ALWAYS: [&str; 7] = ["cache-control", "content-language", "content-length", "content-type", "expires", "last-modified", "pragma"];
    let named: Vec<String> = listed(&headers, "access-control-expose-headers").map(str::to_ascii_lowercase).collect();
    let all = !cookies && named.iter().any(|n| n == "*");
    headers.into_iter().filter(|h| all || ALWAYS.contains(&h.0.as_str()) || named.contains(&h.0)).collect()
}

/// Carries out a request of the page at `page`. `send` sends one message; it is called for
/// permission (a preflight), the request itself and every redirect.
pub fn run(r: &Request, page: &str, send: &mut dyn FnMut(&Message) -> Result<Answer, String>) -> Result<Response, String> {
    let page = Url::parse(page, None);
    let secure = page.as_ref().is_some_and(|p| p.scheme == "https");
    let own = page.map_or_else(|| "null".into(), |p| p.origin());
    if !is_token(&r.method) || matches!(r.method.to_ascii_uppercase().as_str(), "CONNECT" | "TRACE" | "TRACK") {
        return Err(format!("the method '{}' is not allowed", r.method));
    }
    if r.body.len() > MAX_BODY || r.headers.iter().map(|h| h.0.len() + h.1.len()).sum::<usize>() > MAX_HEADERS {
        return Err("the request is too large".into());
    }
    let mut r = r.clone();
    r.headers.retain(|h| is_token(&h.0) && !is_forbidden_header(&h.0) && !h.1.bytes().any(|b| matches!(b, b'\r' | b'\n' | 0)));
    if r.mode == Mode::NoCors {
        if !is_simple_method(&r.method) {
            return Err(format!("the method {} is not allowed in the mode no-cors", r.method));
        }
        r.headers.retain(|h| is_simple_header(&h.0, &h.1));
    }
    let mut url = Url::parse(&r.url, None).ok_or("the address is not valid")?;
    if url.scheme == "data" {
        let (kind, body) = crate::data_url(&r.url).ok_or("the address is not valid")?;
        let headers = alloc::vec![("content-type".into(), kind)];
        return Ok(Response { kind: "basic", url: r.url, status: 200, reason: "OK".into(), headers, body, redirected: false });
    }
    // Who asks, as the servers are told: nobody knows any more after a detour over a third site.
    let mut origin = own.clone();
    let mut foreign = false;
    for hop in 0..=MAX_REDIRECTS {
        if !matches!(url.scheme.as_str(), "http" | "https") {
            return Err(format!("addresses with {}: cannot be fetched", url.scheme));
        }
        if secure && url.scheme == "http" {
            return Err("a secure page may not load anything over an insecure connection".into());
        }
        foreign |= own == "null" || url.origin() != own;
        let cors = foreign && r.mode == Mode::Cors;
        if foreign && r.mode == Mode::SameOrigin {
            return Err("the address belongs to another site".into());
        }
        if cors && hop > 0 && !(url.user.is_empty() && url.password.is_empty()) {
            return Err("a redirect to an address with a password".into());
        }
        let cookies = match r.credentials {
            Credentials::Include => true,
            Credentials::SameOrigin => !foreign,
            Credentials::Omit => false,
        };
        let to = Url { fragment: String::new(), user: String::new(), password: String::new(), ..url.clone() }.to_string();
        if cors {
            ask_first(&r, &to, &origin, cookies, send)?;
        }
        let mut headers = r.headers.clone();
        if cors || !matches!(r.method.as_str(), "GET" | "HEAD") {
            headers.push(("Origin".into(), origin.clone()));
        }
        let m = Message { method: r.method.clone(), url: to, headers, body: r.body.clone(), cookies, cache: r.cache, limit: MAX_ANSWER };
        let mut a = send(&m)?;
        a.headers.iter_mut().for_each(|h| h.0.make_ascii_lowercase());
        if cors {
            check(&a, &origin, cookies)?;
        }
        let next = find(&a.headers, "location").filter(|_| matches!(a.status, 301 | 302 | 303 | 307 | 308));
        if let Some(l) = next {
            match r.redirect {
                Redirect::Error => return Err("the server sent a redirect".into()),
                Redirect::Manual => return Ok(Response { kind: "opaqueredirect", url: r.url, ..Response::default() }),
                Redirect::Follow => {}
            }
            let mut to = Url::parse(l, Some(&url)).ok_or("a redirect to an address that is not valid")?;
            if to.fragment.is_empty() {
                to.fragment = url.fragment.clone();
            }
            // As browsers do it: only 307 and 308 send a form again.
            if a.status == 303 && r.method != "HEAD" || matches!(a.status, 301 | 302) && r.method == "POST" {
                r.method = "GET".into();
                r.body.clear();
                r.headers.retain(|h| !h.0.to_ascii_lowercase().starts_with("content-"));
            }
            if to.origin() != url.origin() {
                r.headers.retain(|h| !h.0.eq_ignore_ascii_case("authorization"));
                if foreign && url.origin() != own {
                    origin = "null".into();
                }
            }
            url = to;
            continue;
        }
        if foreign && r.mode == Mode::NoCors {
            return Ok(Response { kind: "opaque", ..Response::default() });
        }
        if a.body.len() > MAX_ANSWER {
            return Err("the answer is too large".into());
        }
        let headers = if cors { exposed(a.headers, cookies) } else { a.headers };
        return Ok(Response {
            kind: if cors { "cors" } else { "basic" },
            url: Url { fragment: String::new(), ..url }.to_string(),
            redirected: hop > 0,
            status: a.status,
            reason: a.reason,
            headers: headers.into_iter().filter(|h| !h.0.starts_with("set-cookie")).collect(),
            body: a.body,
        });
    }
    Err("too many redirects".into())
}
