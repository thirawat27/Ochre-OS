//! Fetching a page's document, on a loader thread. Nothing here uses the
//! interface, which belongs to another thread: results are typed, and the pages
//! shown for errors are written on the UI thread (`pages`).

use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use rt::http::{CacheMode, Client, Initiator, Jar, Request, Url, charset};

use crate::search;
use crate::tab::Nav;

mod storage;

pub use storage::LOCAL;

/// The user's, mode 0700 (also holds the history, see `store`).
const DIR: &str = "/home/.browser";
const COOKIES: &str = "/home/.browser/cookies.tsv";
const CACHE: &str = "/home/.browser/cache";
/// The pictures of a page may set cookies one after the other: the file is not written for each.
const SAVE_EVERY: Duration = Duration::from_secs(5);

/// How the current page was loaded (shown next to the address bar).
#[derive(Clone, Copy)]
pub enum Security {
    /// The start page or a local file.
    Local,
    /// Plain HTTP.
    Plain,
    /// HTTPS with a verified certificate (all the way to the final URL).
    Secure(rt::net::SessionInfo),
    /// HTTPS that failed (certificate or handshake problem): the error page is shown.
    Broken,
}

/// Why a document could not be fetched.
pub enum FetchError {
    BadUrl,
    TooManyRedirects,
    NoNetwork,
    TimedOut,
    Refused,
    /// The server speaks no TLS version or cipher we do (detail).
    Incompatible(String),
    /// Another TLS failure (detail).
    Tls(String),
    /// Another network error code.
    Net(isize),
    /// An HTTP error status with an empty body.
    Status(u32),
    /// A local file could not be read (error code).
    File(isize),
    Other(String),
}

pub enum FetchOutcome {
    Page {
        /// The URL that finally answered (after redirects).
        url: String,
        html: String,
        sec: Security,
        /// Google sent its no-JavaScript page: these are DuckDuckGo's results.
        google_fallback: bool,
    },
    CertError {
        url: String,
        kind: rt::net::TlsErrorKind,
        detail: String,
    },
    Failed {
        url: String,
        error: FetchError,
        sec: Security,
    },
    /// Not a page: saved to /home/Downloads (the path), or why it was not.
    Download {
        url: String,
        saved: Result<(String, usize), isize>,
    },
}

/// Where downloads go.
pub const DOWNLOADS: &str = "/home/Downloads";

/// Save a download under a name not taken yet; returns its path.
fn save_download(name: &str, data: &[u8]) -> Result<String, isize> {
    if !rt::fs::exists(DOWNLOADS) {
        rt::fs::mkdir(DOWNLOADS)?;
    }
    let taken: Vec<String> = rt::fs::read_dir(DOWNLOADS)?.iter().map(|d| d.name().to_string()).collect();
    let path = format!("{}/{}", DOWNLOADS, browserdata::unique_name(&taken, name));
    rt::fs::write(&path, data)?;
    Ok(path)
}

/// Escape text for inclusion in generated HTML.
pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Resolve a link against the page URL.
pub fn resolve(base: &str, href: &str) -> String {
    let href = href.trim();
    if base.starts_with('/') || base.starts_with("file:") {
        if ["http://", "https://", "about:", "file:"].iter().any(|s| href.starts_with(s)) {
            return href.to_string();
        }
        if href.starts_with("//") {
            return format!("http:{href}");
        }
        let b = base.trim_start_matches("file://");
        let dir = &b[..b.rfind('/').unwrap_or(0)];
        return if href.starts_with('/') { href.to_string() } else { format!("{dir}/{href}") };
    }
    // What is no address fails when it is opened, with a page that says so.
    url::Url::parse(base).and_then(|b| b.join(href)).map_or_else(|_| href.to_string(), String::from)
}

/// The client of all tabs, with the cookies and the cache on disk.
fn client() -> &'static Client {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        // The cache makes its own folder, but only this one.
        if !rt::fs::exists(DIR) {
            let _ = rt::fs::mkdir(DIR);
        }
        let _ = rt::user::chmod(DIR, 0o700);
        let text = rt::fs::read_to_string(COOKIES).unwrap_or_default();
        Client::new().with_cookies(Jar::parse(&text, now())).with_cache(Some(CACHE))
    })
}

fn now() -> u64 {
    rt::time::now_ms() / 1000
}

/// Writes the cookies if they changed: at once, or if the last time was a while ago.
fn save_cookies(at_once: bool) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    // Held while writing, so that two threads do not write the same file.
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if !at_once && last.is_some_and(|l| l.elapsed() < SAVE_EVERY) {
        return;
    }
    let Some(text) = client().cookies(|j| j.take_changed().then(|| j.serialize(now()))).flatten() else { return };
    *last = Some(Instant::now());
    let tmp = format!("{COOKIES}.tmp");
    if let Err(e) = rt::fs::write(&tmp, text.as_bytes()).and_then(|()| rt::fs::rename(&tmp, COOKIES)) {
        rt::println!("browser: cannot save the cookies: {}", abi::err::name(e));
    }
}

/// Writes what sites keep, if some time has passed.
pub fn save() {
    storage::save(false);
}

/// Writes what is not on disk yet; for when the Browser closes.
pub fn flush() {
    save_cookies(true);
    storage::save(true);
}

/// Forgets all cookies and what else sites have kept, also on disk.
pub fn clear_cookies() {
    storage::clear();
    client().cookies(Jar::clear);
    save_cookies(true);
}

/// Forgets all pages and pictures that were kept, also those on disk.
pub fn clear_cache() {
    client().clear_cache();
}

/// `document.cookie` of the page at `page`: without those that scripts must not see.
pub fn script_cookies(page: &str) -> String {
    Url::parse(page).and_then(|u| client().cookies(|j| j.for_script(&u, now()))).unwrap_or_default()
}

/// What `document.cookie = line` does on the page at `page`.
pub fn set_script_cookie(page: &str, line: &str) {
    if let Some(u) = Url::parse(page) {
        client().cookies(|j| j.set_from_script(line, &u, now()));
        save_cookies(false);
    }
}

/// How a document is asked for.
#[derive(Clone, Debug, Default)]
pub struct Ask {
    /// Content type and body of a form that is sent with POST (see `rt::http::form`).
    pub post: Option<(String, Vec<u8>)>,
    /// The page with the link or the form. Without it the user asks, by typing an address.
    pub from: Option<String>,
    /// Do not take it from the cache without asking the server.
    pub reload: bool,
    /// How it goes into the history, if a script says so.
    pub nav: Option<Nav>,
}

/// Part of a page: a style sheet, script, picture or font.
pub struct Fetched {
    /// The address that finally answered.
    pub url: String,
    pub content_type: Option<String>,
    pub bytes: Vec<u8>,
}

impl Fetched {
    /// The text of a style sheet or script, read in its encoding.
    pub fn text(&self) -> String {
        charset::text(&self.bytes, self.content_type.as_deref())
    }
}

/// Fetches a part of the page at `page`, with cookies and the cache. `accept` is the header of
/// this name, such as `text/css,*/*;q=0.1`. Any status but 2xx is an error.
pub fn fetch_resource(url: &str, page: &str, accept: &str) -> Result<Fetched, FetchError> {
    let r = resource_request(url, page, accept).and_then(|q| client().send(&q));
    save_cookies(false);
    let r = r.map_err(|e| why(&e))?;
    if !(200..300).contains(&r.status) {
        return Err(FetchError::Status(r.status));
    }
    Ok(Fetched { content_type: r.header("content-type").map(Into::into), url: r.url, bytes: r.body })
}

fn resource_request(url: &str, page: &str, accept: &str) -> Result<Request, rt::http::Error> {
    let bad = || rt::http::Error::BadUrl;
    let mut to = Url::parse(url).filter(|_| url.contains("://")).ok_or_else(bad)?;
    // A page from a file has no site, so it counts as one of another.
    let from = Url::parse(page).filter(|_| page.contains("://"));
    if let Some(p) = &from
        && p.https
        && !to.https
    {
        // Nothing of an encrypted page comes without encryption; most servers have both.
        (to.https, to.port) = (true, if to.port == 80 { 443 } else { to.port });
    }
    let by = from.map_or(Initiator::User, Initiator::Resource);
    Ok(Request::get(&to.to_string()).header("Accept", accept).by(by))
}

/// Sends one message of a script's request, for [`web::fetch::run`]. `page` is the one that asks.
pub fn send(m: &web::fetch::Message, page: &str) -> Result<web::fetch::Answer, String> {
    // Has no cookies, and forgets what servers want to set.
    static STRANGER: OnceLock<Client> = OnceLock::new();
    let q = script_request(m, page)?;
    let who = if m.cookies { client() } else { STRANGER.get_or_init(Client::new) };
    let r = who.send(&q);
    save_cookies(false);
    r.map(answer).map_err(|e| e.to_string())
}

fn script_request(m: &web::fetch::Message, page: &str) -> Result<Request, String> {
    use rt::http::Method;
    let all = [Method::Get, Method::Head, Method::Post, Method::Put, Method::Patch, Method::Delete, Method::Options];
    let method = all.into_iter().find(|k| k.as_str() == m.method).ok_or_else(|| format!("method {} is not supported", m.method))?;
    let by = Url::parse(page).filter(|_| page.contains("://")).map_or(Initiator::User, Initiator::Resource);
    let mut q = Request::get(&m.url).by(by);
    (q.method, q.headers, q.body) = (method, m.headers.clone(), m.body.clone());
    (q.follow, q.limit) = (false, m.limit);
    q.cache = match m.cache {
        web::fetch::Cache::Default => CacheMode::Normal,
        web::fetch::Cache::Check => CacheMode::Check,
        web::fetch::Cache::Off => CacheMode::Off,
    };
    Ok(q)
}

fn answer(r: rt::http::Response) -> web::fetch::Answer {
    let mut lines = r.head.lines();
    let reason = lines.next().and_then(|l| l.splitn(3, ' ').nth(2)).unwrap_or_default().trim().to_string();
    let headers = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect();
    web::fetch::Answer { status: r.status, reason, headers, body: r.body }
}

/// The address without what was asked for, which is private.
pub fn for_log(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or(url)
}

/// What went wrong, for the page that says so. Problems with a certificate have their own page.
fn why(e: &rt::http::Error) -> FetchError {
    use rt::http::Error as E;
    match e {
        E::Tls(t) if t.kind() == rt::net::TlsErrorKind::Incompatible => FetchError::Incompatible(t.to_string()),
        E::Tls(t) => FetchError::Tls(t.to_string()),
        E::BadUrl => FetchError::BadUrl,
        E::TooManyRedirects => FetchError::TooManyRedirects,
        E::Net(x) if [abi::err::ENOSYS, abi::err::ENODEV, abi::err::ENETDOWN].contains(&-x) => FetchError::NoNetwork,
        E::Net(x) if *x == -abi::err::ETIMEDOUT => FetchError::TimedOut,
        E::Net(x) if *x == -abi::err::ECONNREFUSED => FetchError::Refused,
        // The words for this code are about files.
        E::Net(x) if *x != -abi::err::ENOENT => FetchError::Net(*x),
        other => FetchError::Other(other.to_string()),
    }
}

/// Fetches a document for what was typed, a link, a form or Reload (`about:home` is not fetched: the
/// UI thread writes it).
pub fn fetch_document(url: &str, ask: &Ask) -> FetchOutcome {
    let o = load(url, ask);
    save_cookies(true);
    o
}

fn load(url: &str, ask: &Ask) -> FetchOutcome {
    if url.starts_with('/') || url.starts_with("file://") {
        // The network must not show or guess at files of the user.
        if ask.from.as_deref().is_some_and(|f| f.starts_with("http")) {
            return FetchOutcome::Failed { url: url.to_string(), error: FetchError::BadUrl, sec: Security::Local };
        }
        let p = url.trim_start_matches("file://");
        return match rt::fs::read(p) {
            Ok(d) => {
                let s = charset::page(&d, None);
                let html = if p.ends_with(".html") || p.ends_with(".htm") { s } else { format!("<pre>{}</pre>", esc(&s)) };
                FetchOutcome::Page { url: url.to_string(), html, sec: Security::Local, google_fallback: false }
            }
            Err(e) => FetchOutcome::Failed { url: url.to_string(), error: FetchError::File(e), sec: Security::Local },
        };
    }
    let u = search::to_url(url);
    let typed_scheme = url.trim().contains("://");
    let send = |to: &str| client().send(&document_request(to, ask));
    let mut got = send(&u);
    // A bare name was tried over HTTPS first: fall back to plain HTTP when the
    // site does not speak HTTPS at all (not on certificate errors).
    if !typed_scheme && let (Some(rest), Err(e)) = (u.strip_prefix("https://"), &got) {
        let no_https = matches!(e, rt::http::Error::Net(x) if *x == -abi::err::ECONNREFUSED)
            || matches!(e, rt::http::Error::Tls(t) if t.kind() == rt::net::TlsErrorKind::Incompatible);
        if no_https {
            got = send(&format!("http://{}", rest));
        }
    }
    match got {
        Ok(r) if r.status < 400 && !browserdata::is_page(r.header("content-type"), r.header("content-disposition")) => {
            let name = browserdata::download_name(&r.url, r.header("content-disposition"), r.header("content-type"));
            let saved = save_download(&name, &r.body).map(|p| (p, r.body.len()));
            FetchOutcome::Download { url: r.url, saved }
        }
        Ok(r) => {
            let text = charset::page(&r.body, r.header("content-type"));
            // Google sends clients without JavaScript a page with no results:
            // show the same search from DuckDuckGo's script-free HTML version.
            if let Some(q) = search::google_query(&r.url).or_else(|| search::google_query(&u))
                && search::needs_javascript(&text)
            {
                rt::println!("browser: google needs javascript, searching duckduckgo");
                return match load(&search::fallback_url(&q), &Ask::default()) {
                    FetchOutcome::Page { url, html, sec, .. } => FetchOutcome::Page { url, html, sec, google_fallback: true },
                    other => other,
                };
            }
            let is_html = r.header("content-type").is_some_and(|c| c.to_ascii_lowercase().contains("text/html")) || text.trim_start().starts_with('<');
            let sec = match r.secure {
                Some(info) => Security::Secure(info),
                None => Security::Plain,
            };
            if r.status >= 400 && text.trim().is_empty() {
                return FetchOutcome::Failed { url: r.url, error: FetchError::Status(r.status), sec };
            }
            let html = if is_html { text } else { format!("<pre>{}</pre>", esc(&text)) };
            FetchOutcome::Page { url: r.url, html, sec, google_fallback: false }
        }
        Err(e) => {
            rt::println!("browser: {}: {}", for_log(&u), e);
            if let rt::http::Error::Tls(t) = &e
                && t.kind().is_certificate()
            {
                return FetchOutcome::CertError { url: u, kind: t.kind(), detail: t.to_string() };
            }
            let sec = if u.starts_with("https://") { Security::Broken } else { Security::Plain };
            FetchOutcome::Failed { url: u, error: why(&e), sec }
        }
    }
}

fn document_request(url: &str, ask: &Ask) -> Request {
    let mut q = match &ask.post {
        Some((kind, body)) => Request::post(url, kind, body.clone()),
        None => Request::get(url),
    };
    if ask.reload {
        q.cache = CacheMode::Check;
    }
    if let Some(from) = ask.from.as_deref().filter(|f| f.contains("://")).and_then(Url::parse) {
        q.initiator = Initiator::Link(from);
    }
    q.header("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_count_from_the_page() {
        for (base, href, want) in [
            ("http://a.b/c", "../d?x=1", "http://a.b/d?x=1"),
            ("http://a.b/c/d?q", "./e/../f", "http://a.b/c/f"),
            ("http://a.b/c?q", "?r", "http://a.b/c?r"),
            ("http://a.b/c", "#p", "http://a.b/c#p"),
            ("https://a.b/c", " //d.e/f ", "https://d.e/f"),
            ("http://a.b", "x", "http://a.b/x"),
            ("http://a.b/", "mailto:x@y", "mailto:x@y"),
            ("http://a.b/", "http://[", "http://["),
            ("/home/a/b.html", "c d.html", "/home/a/c d.html"),
            ("file:///home/a/b.html", "/home/c", "/home/c"),
            ("/home/b.html", "http://a.b/", "http://a.b/"),
        ] {
            assert_eq!(resolve(base, href), want);
        }
    }

    #[test]
    fn documents_are_asked_for_as_a_page_wants_it() {
        let q = document_request("https://a.test/", &Ask::default());
        assert_eq!((q.method.as_str(), &q.initiator, q.cache), ("GET", &Initiator::User, CacheMode::Normal));
        let ask = Ask { post: Some(("text/plain".into(), b"x".to_vec())), from: Some("https://b.test/p".into()), reload: true, nav: None };
        let q = document_request("https://a.test/", &ask);
        assert_eq!((q.method.as_str(), q.body.as_slice(), q.cache), ("POST", b"x".as_slice(), CacheMode::Check));
        assert_eq!(q.initiator, Initiator::Link(Url::parse("https://b.test/p").unwrap()));
        let ask = Ask { from: Some("https://b.test/p".into()), ..Ask::default() };
        assert!(matches!(load("file:///home/x", &ask), FetchOutcome::Failed { error: FetchError::BadUrl, .. }));
        // A screen of the Browser is no page.
        let q = document_request("https://a.test/", &Ask { from: Some("about:home".into()), ..Ask::default() });
        assert_eq!(q.initiator, Initiator::User);
    }

    #[test]
    fn encrypted_pages_get_encrypted_parts() {
        let to = |url, page| resource_request(url, page, "*/*").map(|q| q.url).ok();
        assert_eq!(to("http://b.test/i.png", "https://a.test/").as_deref(), Some("https://b.test/i.png"));
        assert_eq!(to("http://b.test/i.png", "http://a.test/").as_deref(), Some("http://b.test/i.png"));
        // Pages from the network must not read files.
        for bad in ["file:///home/x", "/home/x", "data:,x", ""] {
            assert_eq!(to(bad, "http://a.test/"), None, "{bad}");
        }
    }

    #[test]
    fn requests_of_scripts_are_sent_as_they_are() {
        use web::fetch::{Cache, Message};
        let headers = vec![("X-A".to_string(), "1".to_string())];
        let m = Message {
            method: "PUT".into(),
            url: "https://b.test/x".into(),
            headers: headers.clone(),
            body: b"b".to_vec(),
            cookies: true,
            cache: Cache::Off,
            limit: 9,
        };
        let q = script_request(&m, "https://a.test/p").unwrap();
        assert_eq!(
            (q.method.as_str(), &q.headers, q.body.as_slice(), q.cache, q.follow, q.limit),
            ("PUT", &headers, b"b".as_slice(), CacheMode::Off, false, 9)
        );
        assert_eq!(q.initiator, Initiator::Resource(Url::parse("https://a.test/p").unwrap()));
        assert!(script_request(&Message { method: "BREW".into(), ..m }, "https://a.test/p").is_err());
        let head = "HTTP/1.1 404 Not Found\r\nA: b: c\r\nSet-Cookie: x=1\r\n".to_string();
        let a = answer(rt::http::Response { url: String::new(), status: 404, head, body: Vec::new(), secure: None, from_cache: false });
        assert_eq!((a.status, a.reason.as_str(), a.headers[0].1.as_str(), a.headers.len()), (404, "Not Found", "b: c", 2));
    }

    #[test]
    fn logs_and_errors_are_clear() {
        assert_eq!(for_log("https://a.test/find?q=private#x"), "https://a.test/find");
        assert!(matches!(why(&rt::http::Error::Net(-abi::err::ETIMEDOUT)), FetchError::TimedOut));
        assert!(matches!(why(&rt::http::Error::Net(-abi::err::ECONNREFUSED)), FetchError::Refused));
        assert!(matches!(why(&rt::http::Error::Net(-abi::err::ENETDOWN)), FetchError::NoNetwork));
        assert!(matches!(why(&rt::http::Error::Net(-abi::err::ENOENT)), FetchError::Other(t) if t == "server name not found"));
    }
}
