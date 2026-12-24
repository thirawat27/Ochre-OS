//! Answers kept in memory and on disk (RFC 9111, as the cache of one user).

use alloc::format;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;

use super::date;
use super::decode::crc32;
use super::header;
use super::headers;
use crate::fs;
use crate::net::SessionInfo;

/// Largest answer kept.
const MAX_ENTRY: usize = 4 << 20;
/// Bytes in memory and on disk, and files on disk.
const MAX_MEMORY: usize = 16 << 20;
const MAX_DISK: u64 = 48 << 20;
const MAX_FILES: usize = 1500;
/// An answer that only has a date of change counts as new for a tenth of its age, up to a week.
const MAX_GUESS: u64 = 7 * 86_400;
const MAGIC: &str = "ochre-cache 1";

/// An answer that was kept.
#[derive(Clone)]
pub(super) struct Entry {
    pub url: String,
    pub status: u32,
    pub head: String,
    /// Without encodings.
    pub body: Vec<u8>,
    pub secure: Option<SessionInfo>,
    /// When it came (Unix time).
    pub stored: u64,
    /// The request headers it depends on. Only sums: cookies may be among them.
    pub vary: Vec<(String, u64)>,
}

fn sum(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

/// The value of a directive of `Cache-Control`; empty if it has none.
fn directive<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    headers(head, "cache-control").flat_map(|v| v.split(',')).find_map(|d| {
        let (k, v) = d.split_once('=').unwrap_or((d, ""));
        k.trim().eq_ignore_ascii_case(name).then(|| v.trim().trim_matches('"'))
    })
}

/// Seconds for which an answer is good without asking.
fn lifetime(head: &str, stored: u64) -> u64 {
    if directive(head, "no-cache").is_some() {
        return 0;
    }
    if let Some(age) = directive(head, "max-age") {
        // A number too large is a long time; anything else is none.
        return age.parse().unwrap_or(if !age.is_empty() && age.bytes().all(|b| b.is_ascii_digit()) { u64::MAX } else { 0 });
    }
    let sent = header(head, "date").and_then(date::parse).unwrap_or(stored);
    if let Some(e) = header(head, "expires") {
        return date::parse(e).map_or(0, |e| e.saturating_sub(sent));
    }
    if header(head, "pragma").is_some_and(|p| p.eq_ignore_ascii_case("no-cache")) {
        return 0;
    }
    header(head, "last-modified").and_then(date::parse).map_or(0, |m| (sent.saturating_sub(m) / 10).min(MAX_GUESS))
}

impl Entry {
    /// An answer worth keeping: allowed, and either good for a while or easy to ask about.
    pub fn new(url: String, status: u32, head: &str, body: &[u8], secure: Option<SessionInfo>, now: u64, sent: &[(String, String)]) -> Option<Entry> {
        let vary: Vec<String> = headers(head, "vary").flat_map(|v| v.split(',')).map(|v| v.trim().to_ascii_lowercase()).collect();
        let good = matches!(status, 200 | 203 | 301 | 308 | 404 | 410) && directive(head, "no-store").is_none() && !vary.iter().any(|v| v == "*");
        let known = lifetime(head, now) > 0 || header(head, "etag").is_some() || header(head, "last-modified").is_some();
        if !good || !known || body.len() + head.len() > MAX_ENTRY {
            return None;
        }
        let vary = vary.into_iter().filter(|v| !v.is_empty()).map(|v| (v.clone(), sum(value(sent, &v)))).collect();
        // A cookie is set once, when the answer comes, not again whenever it is used.
        let head = lines_without(head, &["set-cookie", "set-cookie2"]);
        Some(Entry { url, status, head, body: body.to_vec(), secure, stored: now, vary })
    }

    pub fn is_fresh(&self, now: u64) -> bool {
        let before = header(&self.head, "age").and_then(|a| a.parse().ok()).unwrap_or(0);
        // A clock set back makes an answer old, not new for ever.
        now >= self.stored && (now - self.stored).saturating_add(before) < lifetime(&self.head, self.stored)
    }

    pub fn fits(&self, sent: &[(String, String)]) -> bool {
        self.vary.iter().all(|(k, v)| sum(value(sent, k)) == *v)
    }

    /// The headers with which to ask whether the answer is still the same.
    pub fn questions(&self) -> Vec<(String, String)> {
        let ask = |of: &str, with: &str| header(&self.head, of).map(|v| (with.to_string(), v.to_string()));
        [ask("etag", "If-None-Match"), ask("last-modified", "If-Modified-Since")].into_iter().flatten().collect()
    }

    /// It is still the same, says the `304` with this head.
    pub fn renew(&mut self, head: &str, now: u64) {
        const OWN: [&str; 7] = ["content-length", "content-encoding", "content-type", "transfer-encoding", "connection", "set-cookie", "set-cookie2"];
        let new: Vec<&str> =
            head.lines().skip(1).filter(|l| l.split_once(':').is_some_and(|(k, _)| !OWN.contains(&k.trim().to_ascii_lowercase().as_str()))).collect();
        let names: Vec<&str> = new.iter().filter_map(|l| l.split_once(':')).map(|(k, _)| k.trim()).chain(["age"]).collect();
        self.head = lines_without(&self.head, &names);
        for l in new {
            self.head.push_str(l);
            self.head.push_str("\r\n");
        }
        self.stored = now;
    }

    fn save(&self) -> Vec<u8> {
        let vary: Vec<String> = self.vary.iter().map(|(k, v)| format!("{k}={v}")).collect();
        let (version, suite) = self.secure.map_or(("", ""), |s| (s.version, s.suite));
        let mut data = self.head.clone().into_bytes();
        data.extend_from_slice(&self.body);
        let sizes = format!("{} {} {}", self.head.len(), self.body.len(), crc32(&data));
        let mut out = format!("{MAGIC}\n{}\n{}\n{}\n{version}\n{suite}\n{}\n{sizes}\n", self.url, self.status, self.stored, vary.join(",")).into_bytes();
        out.append(&mut data);
        out
    }

    /// Reads a file, which may be damaged or cut.
    fn load(data: &[u8]) -> Option<Entry> {
        let mut parts = data.splitn(9, |&b| b == b'\n');
        let mut line = || core::str::from_utf8(parts.next()?).ok();
        if line()? != MAGIC {
            return None;
        }
        let (url, status, stored) = (line()?.to_string(), line()?.parse().ok()?, line()?.parse().ok()?);
        let secure = match (line()?, line()?) {
            ("", _) => None,
            (version, suite) => Some(session(version, suite)?),
        };
        let vary = line()?.split(',').filter_map(|v| v.split_once('=')).map(|(k, v)| Some((k.to_string(), v.parse().ok()?))).collect::<Option<_>>()?;
        let sizes: Vec<usize> = line()?.split(' ').map(|n| n.parse().ok()).collect::<Option<_>>()?;
        let ([head, body, crc], data) = (sizes[..].try_into().ok()?, parts.next()?);
        if head > data.len() || data.len() - head != body || crc32(data) as usize != crc || url.starts_with("https:") != secure.is_some() {
            return None;
        }
        Some(Entry { url, status, head: String::from_utf8(data[..head].to_vec()).ok()?, body: data[head..].to_vec(), secure, stored, vary })
    }
}

/// What was agreed on when the answer came, in the words of the TLS library.
fn session(version: &str, suite: &str) -> Option<SessionInfo> {
    let version = ["TLS 1.3", "TLS 1.2", "TLS"].into_iter().find(|v| *v == version)?;
    let known = [
        "TLS13_AES_128_GCM_SHA256",
        "TLS13_AES_256_GCM_SHA384",
        "TLS13_CHACHA20_POLY1305_SHA256",
        "TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256",
        "TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384",
        "TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256",
        "TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256",
        "TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384",
        "TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256",
    ];
    Some(SessionInfo { version, suite: known.into_iter().find(|s| *s == suite).unwrap_or("?"), resumed: false })
}

fn value<'a>(sent: &'a [(String, String)], name: &str) -> &'a str {
    sent.iter().find(|h| h.0.eq_ignore_ascii_case(name)).map_or("", |h| &h.1)
}

pub(super) fn lines_without(head: &str, names: &[&str]) -> String {
    let gone = |l: &str| l.split_once(':').is_some_and(|(k, _)| names.iter().any(|n| n.eq_ignore_ascii_case(k.trim())));
    head.lines().enumerate().filter(|(i, l)| *i == 0 || !gone(l)).flat_map(|(_, l)| [l, "\r\n"]).collect()
}

struct File {
    name: String,
    size: u64,
    used: u64,
}

pub(super) struct Cache {
    /// The one used last is at the end.
    memory: Vec<Arc<Entry>>,
    dir: Option<String>,
    files: Vec<File>,
}

impl Cache {
    /// With a folder for the files, or only in memory.
    pub fn new(dir: Option<&str>) -> Cache {
        let mut c = Cache { memory: Vec::new(), dir: dir.map(Into::into), files: Vec::new() };
        for e in dir.and_then(|d| fs::read_dir(d).ok()).unwrap_or_default() {
            // Only files that are its own: nothing else is ever removed.
            let own = e.name().strip_suffix(".cache").is_some_and(|n| n.len() == 16 && n.bytes().all(|b| b.is_ascii_hexdigit()));
            if own && e.is_dir == 0 {
                c.files.push(File { name: e.name().into(), size: e.size, used: e.mtime });
            }
        }
        c
    }

    pub fn find(&mut self, url: &str, now: u64) -> Option<Arc<Entry>> {
        if let Some(i) = self.memory.iter().position(|e| e.url == url) {
            let e = self.memory.remove(i);
            self.memory.push(e.clone());
            return Some(e);
        }
        let (dir, name) = (self.dir.as_ref()?, file_name(url));
        let i = self.files.iter().position(|f| f.name == name)?;
        let small = self.files[i].size <= 2 * MAX_ENTRY as u64;
        let found = small.then(|| fs::read(&fs::join(dir, &name)).ok()).flatten().and_then(|d| Entry::load(&d));
        match found {
            Some(e) if e.url == url => {
                self.files[i].used = now;
                let e = Arc::new(e);
                self.remember(e.clone());
                Some(e)
            }
            // Another address with the same sum.
            Some(_) => None,
            None => {
                self.remove_file(i);
                None
            }
        }
    }

    fn remember(&mut self, e: Arc<Entry>) {
        self.memory.retain(|o| o.url != e.url);
        self.memory.push(e);
        let size = |e: &Arc<Entry>| e.body.len() + e.head.len() + e.url.len();
        let mut all: usize = self.memory.iter().map(size).sum();
        while all > MAX_MEMORY {
            all -= size(&self.memory.remove(0));
        }
    }

    pub fn keep(&mut self, e: Entry, now: u64) {
        let e = Arc::new(e);
        self.remember(e.clone());
        let Some(dir) = self.dir.clone() else { return };
        if self.files.is_empty() && !fs::exists(&dir) {
            let _ = fs::mkdir(&dir);
            let _ = crate::user::chmod(&dir, 0o700);
        }
        let (name, data) = (file_name(&e.url), e.save());
        if let Some(i) = self.files.iter().position(|f| f.name == name) {
            self.files.remove(i);
        }
        let path = fs::join(&dir, &name);
        // Without waiting for the disk: a file cut by a crash is found out by its checksum.
        if fs::File::create(&path).and_then(|f| f.write_all(&data)).is_err() {
            let _ = fs::remove(&path);
            return;
        }
        self.files.push(File { name, size: data.len() as u64, used: now });
        while self.files.len() > MAX_FILES || self.files.iter().map(|f| f.size).sum::<u64>() > MAX_DISK {
            let Some((i, _)) = self.files.iter().enumerate().min_by_key(|f| f.1.used) else { break };
            self.remove_file(i);
        }
    }

    pub fn forget(&mut self, url: &str) {
        self.memory.retain(|e| e.url != url);
        let name = file_name(url);
        if let Some(i) = self.files.iter().position(|f| f.name == name) {
            self.remove_file(i);
        }
    }

    fn remove_file(&mut self, i: usize) {
        let f = self.files.remove(i);
        if let Some(d) = &self.dir {
            let _ = fs::remove(&fs::join(d, &f.name));
        }
    }

    pub fn clear(&mut self) {
        self.memory.clear();
        while !self.files.is_empty() {
            self.remove_file(self.files.len() - 1);
        }
    }
}

fn file_name(url: &str) -> String {
    format!("{:016x}.cache", sum(url))
}
