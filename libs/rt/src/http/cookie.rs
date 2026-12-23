//! Cookies after RFC 6265 and its successor (`SameSite`, the `__Host-` and `__Secure-` prefixes).

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use super::Method;
use super::date;
use super::url::{Url, is_public_suffix, site};

/// Longest name and value together.
const MAX_PAIR: usize = 4096;
/// Longest value of an attribute; longer ones do not count.
const MAX_ATTRIBUTE: usize = 1024;
/// Most cookies of one site, and of all.
const MAX_OF_SITE: usize = 180;
const MAX_COOKIES: usize = 3000;
/// Largest file of cookies; the ones not used for longest stay out of it.
const MAX_FILE: usize = 1 << 20;
/// No cookie lives longer (400 days).
const MAX_AGE: u64 = 400 * 86_400;
/// Longest `Cookie` header sent: servers refuse longer ones with an error.
const MAX_HEADER: usize = 16 * 1024;

/// Who starts a request. Decides which cookies go with it, and what `Referer` says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Initiator {
    /// The user, by typing an address or choosing a bookmark.
    #[default]
    User,
    /// The page at this address, by a link or a form: the answer takes its place.
    Link(Url),
    /// The page at this address, for a part of itself: pictures, scripts, style sheets.
    Resource(Url),
}

impl Initiator {
    pub(super) fn page(&self) -> Option<&Url> {
        match self {
            Initiator::User => None,
            Initiator::Link(u) | Initiator::Resource(u) => Some(u),
        }
    }

    /// Whether another site is behind a request to `url`.
    fn is_foreign(&self, url: &Url) -> bool {
        self.page().is_some_and(|p| p.https != url.https || site(&p.host) != site(&url.host))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SameSite {
    None,
    Lax,
    Strict,
}

#[derive(Clone, Debug)]
struct Cookie {
    name: String,
    value: String,
    domain: String,
    /// Only for `domain` itself, not for names below it.
    host_only: bool,
    path: String,
    secure: bool,
    http_only: bool,
    same_site: SameSite,
    /// Unix time; `None` ends with the program.
    expires: Option<u64>,
    created: u64,
    used: u64,
}

impl Cookie {
    fn is_for(&self, url: &Url) -> bool {
        let host = if self.host_only { url.host == self.domain } else { domain_matches(&url.host, &self.domain) };
        host && path_matches(url.path_only(), &self.path) && (url.https || !self.secure)
    }

    fn alive(&self, now: u64) -> bool {
        self.expires.is_none_or(|e| e > now)
    }

    fn same(&self, o: &Cookie) -> bool {
        self.name == o.name && self.domain == o.domain && self.host_only == o.host_only && self.path == o.path
    }

    /// Makes `value` of a line `Name=value; Attribute; …` that the server at `url` or, with
    /// `script`, a page of it has set.
    fn parse(line: &str, url: &Url, script: bool, now: u64) -> Option<Cookie> {
        if line.bytes().any(|b| b != b'\t' && b.is_ascii_control()) {
            return None;
        }
        let mut parts = line.split(';');
        let pair = parts.next()?;
        let (name, value) = pair.split_once('=').unwrap_or(("", pair));
        let (name, value) = (name.trim(), value.trim());
        if name.len() + value.len() > MAX_PAIR || (name.is_empty() && value.is_empty()) {
            return None;
        }
        let path = url.path_only();
        let folder = path[..path.rfind('/').unwrap_or(0)].to_string();
        let mut c = Cookie {
            name: name.into(),
            value: value.into(),
            domain: url.host.clone(),
            host_only: true,
            path: if folder.is_empty() { "/".into() } else { folder },
            secure: false,
            http_only: false,
            // What browsers take when nothing is said.
            same_site: SameSite::Lax,
            expires: None,
            created: now,
            used: now,
        };
        let (mut max_age, mut path_given) = (false, false);
        for part in parts {
            let (k, v) = part.split_once('=').unwrap_or((part, ""));
            let v = v.trim();
            if v.len() > MAX_ATTRIBUTE {
                continue;
            }
            match k.trim().to_ascii_lowercase().as_str() {
                "expires" if !max_age => {
                    if let Some(t) = date::parse(v) {
                        c.expires = Some(t.min(now + MAX_AGE));
                    }
                }
                "max-age" => {
                    let digits = v.strip_prefix('-').unwrap_or(v);
                    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                        // Too many digits for a number are a long time, too.
                        let age = if v.starts_with('-') { 0 } else { v.parse().unwrap_or(MAX_AGE).min(MAX_AGE) };
                        (c.expires, max_age) = (Some(if age == 0 { 0 } else { now + age }), true);
                    }
                }
                "domain" => {
                    let d = v.strip_prefix('.').unwrap_or(v).to_ascii_lowercase();
                    (c.host_only, c.domain) = if d.is_empty() { (true, url.host.clone()) } else { (false, d) };
                }
                "path" => {
                    path_given = v.starts_with('/');
                    if path_given {
                        c.path = v.into();
                    }
                }
                "secure" => c.secure = true,
                "httponly" => c.http_only = true,
                "samesite" => {
                    c.same_site = match v.to_ascii_lowercase().as_str() {
                        "none" => SameSite::None,
                        "strict" => SameSite::Strict,
                        _ => SameSite::Lax,
                    }
                }
                _ => {}
            }
        }
        if !c.host_only {
            // An address in numbers has nothing below it, and nobody owns all of `co.th`.
            let whole = crate::net::Addr::parse(&url.host).is_some() || is_public_suffix(&c.domain);
            if whole && c.domain == url.host {
                c.host_only = true;
            } else if whole || !domain_matches(&url.host, &c.domain) {
                return None;
            }
        }
        // A cookie without a name could pass for one with such a prefix.
        let shown = if c.name.is_empty() { &c.value } else { &c.name }.to_ascii_lowercase();
        let good = !(c.secure && !url.https)
            && !(script && c.http_only)
            && (c.same_site != SameSite::None || c.secure)
            && (!shown.starts_with("__secure-") || c.secure && !c.name.is_empty())
            && (!shown.starts_with("__host-") || c.secure && c.host_only && path_given && c.path == "/" && !c.name.is_empty());
        good.then_some(c)
    }

    /// A line of the file.
    fn save(&self) -> String {
        let flags = [(self.host_only, 'h'), (self.secure, 's'), (self.http_only, 'o')];
        let flags: String = flags.iter().filter(|f| f.0).map(|f| f.1).chain(['-']).collect();
        let same = match self.same_site {
            SameSite::None => 'n',
            SameSite::Lax => 'l',
            SameSite::Strict => 's',
        };
        let safe = |s: &str| s.replace('\\', "\\\\").replace('\t', "\\t");
        format!(
            "{}\t{}\t{flags}\t{same}\t{}\t{}\t{}\t{}\t{}\n",
            self.domain,
            safe(&self.path),
            self.expires.unwrap_or(0),
            self.created,
            self.used,
            safe(&self.name),
            safe(&self.value)
        )
    }

    fn load(line: &str) -> Option<Cookie> {
        let plain = |s: &str| {
            let (mut out, mut it) = (String::new(), s.chars());
            while let Some(c) = it.next() {
                out.push(match c {
                    '\\' if it.next()? == 't' => '\t',
                    c => c,
                });
            }
            Some(out)
        };
        let f: Vec<&str> = line.split('\t').collect();
        let [domain, path, flags, same, expires, created, used, name, value] = f[..] else { return None };
        let bad = |s: &str| s.bytes().any(|b| b != b'\t' && b.is_ascii_control());
        if domain.is_empty() || bad(line) || line.len() > 2 * (MAX_PAIR + MAX_ATTRIBUTE) + 512 {
            return None;
        }
        Some(Cookie {
            name: plain(name)?,
            value: plain(value)?,
            domain: domain.into(),
            host_only: flags.contains('h'),
            path: plain(path)?,
            secure: flags.contains('s'),
            http_only: flags.contains('o'),
            same_site: match same {
                "n" => SameSite::None,
                "l" => SameSite::Lax,
                "s" => SameSite::Strict,
                _ => return None,
            },
            expires: Some(expires.parse().ok()?),
            created: created.parse().ok()?,
            used: used.parse().ok()?,
        })
    }
}

fn domain_matches(host: &str, domain: &str) -> bool {
    host == domain || host.strip_suffix(domain).is_some_and(|h| h.ends_with('.')) && crate::net::Addr::parse(host).is_none()
}

fn path_matches(path: &str, of: &str) -> bool {
    path.strip_prefix(of).is_some_and(|rest| rest.is_empty() || of.ends_with('/') || rest.starts_with('/'))
}

/// The cookies of a program.
#[derive(Default)]
pub struct Jar {
    all: Vec<Cookie>,
    changed: bool,
}

impl Jar {
    pub fn new() -> Jar {
        Jar::default()
    }

    /// The cookies in the text of a file. Lines that are damaged are left out.
    pub fn parse(text: &str, now: u64) -> Jar {
        let good = |c: &Cookie| c.alive(now) && c.expires.is_some_and(|e| e <= now.saturating_add(MAX_AGE));
        Jar { all: text.lines().take(MAX_COOKIES).filter_map(Cookie::load).filter(good).collect(), changed: false }
    }

    /// The text for a file: the cookies that outlive the program.
    pub fn serialize(&self, now: u64) -> String {
        let mut keep: Vec<&Cookie> = self.all.iter().filter(|c| c.expires.is_some() && c.alive(now)).collect();
        keep.sort_by_key(|c| core::cmp::Reverse(c.used));
        let mut out = String::new();
        for line in keep.into_iter().map(Cookie::save) {
            if out.len() + line.len() > MAX_FILE {
                break;
            }
            out.push_str(&line);
        }
        out
    }

    /// Whether something changed since the last call.
    pub fn take_changed(&mut self) -> bool {
        core::mem::take(&mut self.changed)
    }

    pub fn clear(&mut self) {
        (self.all, self.changed) = (Vec::new(), true);
    }

    pub fn len(&self) -> usize {
        self.all.len()
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// Keeps the cookie of a `Set-Cookie` header in an answer from `url`.
    pub fn set(&mut self, line: &str, url: &Url, by: &Initiator, now: u64) {
        let Some(c) = Cookie::parse(line, url, false, now) else { return };
        // A picture from elsewhere cannot place cookies that are only for its own site.
        if matches!(by, Initiator::Resource(_)) && by.is_foreign(url) && c.same_site != SameSite::None {
            return;
        }
        self.keep(c, url, false, now);
    }

    /// What `document.cookie = line` does on the page at `url`.
    pub fn set_from_script(&mut self, line: &str, url: &Url, now: u64) {
        if let Some(c) = Cookie::parse(line, url, true, now) {
            self.keep(c, url, true, now);
        }
    }

    fn keep(&mut self, mut c: Cookie, url: &Url, script: bool, now: u64) {
        // Without encryption somebody on the way could replace a cookie that is only for HTTPS.
        let covers = |o: &Cookie| {
            o.secure && o.name == c.name && (domain_matches(&o.domain, &c.domain) || domain_matches(&c.domain, &o.domain)) && path_matches(&c.path, &o.path)
        };
        if !url.https && self.all.iter().any(covers) {
            return;
        }
        if let Some(i) = self.all.iter().position(|o| o.same(&c)) {
            if script && self.all[i].http_only {
                return;
            }
            // Its place in the header stays.
            c.created = self.all[i].created;
            self.all.remove(i);
            self.changed = true;
        }
        if !c.alive(now) {
            return;
        }
        let owner = site(&c.domain).to_string();
        self.all.push(c);
        self.changed = true;
        self.all.retain(|c| c.alive(now));
        while self.all.iter().filter(|c| site(&c.domain) == owner).count() > MAX_OF_SITE {
            self.drop_oldest(|c| site(&c.domain) == owner);
        }
        while self.all.len() > MAX_COOKIES {
            self.drop_oldest(|_| true);
        }
    }

    fn drop_oldest(&mut self, of: impl Fn(&Cookie) -> bool) {
        if let Some((i, _)) = self.all.iter().enumerate().filter(|c| of(c.1)).min_by_key(|c| c.1.used) {
            self.all.remove(i);
        }
    }

    /// The `Cookie` header for a request to `url`; empty without cookies.
    pub fn header(&mut self, url: &Url, by: &Initiator, method: Method, now: u64) -> String {
        let foreign = by.is_foreign(url);
        let link = matches!(by, Initiator::Link(_)) && method.is_safe();
        let sent = |c: &Cookie| match c.same_site {
            _ if !foreign => true,
            SameSite::None => true,
            SameSite::Lax => link,
            SameSite::Strict => false,
        };
        self.list(url, now, sent)
    }

    /// `document.cookie` of the page at `url`: without the cookies that are not for scripts.
    pub fn for_script(&mut self, url: &Url, now: u64) -> String {
        self.list(url, now, |c| !c.http_only)
    }

    fn list(&mut self, url: &Url, now: u64, wanted: impl Fn(&Cookie) -> bool) -> String {
        let mut found: Vec<&mut Cookie> = self.all.iter_mut().filter(|c| c.alive(now) && c.is_for(url) && wanted(c)).collect();
        found.sort_by_key(|c| (core::cmp::Reverse(c.path.len()), c.created));
        let mut out = String::new();
        for c in found {
            if out.len() + c.name.len() + c.value.len() + 3 > MAX_HEADER {
                continue;
            }
            c.used = now;
            if !out.is_empty() {
                out.push_str("; ");
            }
            if !c.name.is_empty() {
                out.push_str(&c.name);
                out.push('=');
            }
            out.push_str(&c.value);
        }
        out
    }
}
