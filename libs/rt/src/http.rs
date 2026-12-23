//! HTTP/1.1 client over TCP or TLS: `http://` and `https://` requests with redirects,
//! `Content-Length`, chunked transfer encoding, gzip, deflate and brotli.
//!
//! ```ignore
//! let r = rt::http::get("https://example.com/")?;
//! if r.secure.is_some() { /* verified TLS all the way to the final URL */ }
//! ```
//!
//! [`Client`] also has cookies, a cache and other methods than GET. Connections are kept for the
//! next request to the same server.
//!
//! HTTPS certificates are always verified (see [`crate::net::tls_config`]); a failure is
//! reported as [`Error::Tls`], and [`Error::tls_kind`] tells certificate problems apart.

mod cache;
pub mod charset;
mod client;
mod cookie;
mod date;
mod decode;
pub mod form;
#[cfg(test)]
mod tests;
mod url;
mod wire;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

pub use client::{CacheMode, Client, Method, Request};
pub use cookie::{Initiator, Jar};
pub use url::Url;
pub use wire::{Link, System};

use crate::net::{SessionInfo, TlsConnectError};

/// Largest response body accepted (after decompression).
pub const MAX_BODY: usize = 16 << 20;

/// A completed response.
pub struct Response {
    /// The URL that finally answered (after redirects).
    pub url: String,
    /// Status code, e.g. 200.
    pub status: u32,
    /// The status line and header lines, as received.
    pub head: String,
    /// The body, with transfer and content encodings removed.
    pub body: Vec<u8>,
    /// For HTTPS: the TLS parameters of the final connection. `None` for plain HTTP.
    pub secure: Option<SessionInfo>,
    /// It was kept from an earlier request.
    pub from_cache: bool,
}

impl Response {
    /// The value of the first header called `name` (case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        header(&self.head, name)
    }

    /// The header lines that scripts of a page may see: `Set-Cookie` can hold cookies that are
    /// kept from them.
    pub fn headers_for_scripts(&self) -> String {
        cache::lines_without(&self.head, &["set-cookie", "set-cookie2"]).split_inclusive('\n').skip(1).collect()
    }
}

/// Why a request failed.
#[derive(Debug)]
pub enum Error {
    /// The URL is not a valid `http://` or `https://` URL.
    BadUrl,
    /// The request itself cannot be sent.
    BadRequest(&'static str),
    /// Name resolution, connection or transfer failed (negative error code). `ENOENT`: there is
    /// no server with this name.
    Net(isize),
    /// The TLS handshake or connection failed.
    Tls(tls::Error),
    /// The server's response could not be understood.
    BadResponse(&'static str),
    /// The response is larger than [`MAX_BODY`] or the limit of the request.
    TooLarge,
    /// One redirect after the other.
    TooManyRedirects,
}

impl Error {
    /// For TLS failures, what kind (certificate problems are `kind.is_certificate()`).
    pub fn tls_kind(&self) -> Option<tls::ErrorKind> {
        match self {
            Error::Tls(e) => Some(e.kind()),
            _ => None,
        }
    }

    /// A negative error code for callers that only deal in codes.
    pub fn code(&self) -> isize {
        match self {
            Error::Net(e) => *e,
            Error::Tls(tls::Error::Io(e)) => *e,
            Error::BadUrl | Error::BadRequest(_) => -abi::err::EINVAL,
            Error::TooLarge => -abi::err::E2BIG,
            _ => -abi::err::EIO,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::BadUrl => f.write_str("invalid URL (use http:// or https://)"),
            Error::BadRequest(why) => write!(f, "bad request: {why}"),
            Error::Net(e) if *e == -abi::err::ENOENT => f.write_str("server name not found"),
            Error::Net(e) => f.write_str(abi::err::name(*e)),
            Error::Tls(e) => write!(f, "{e}"),
            Error::BadResponse(why) => write!(f, "bad response from server: {why}"),
            Error::TooLarge => f.write_str("response too large"),
            Error::TooManyRedirects => f.write_str("too many redirects"),
        }
    }
}

impl From<TlsConnectError> for Error {
    fn from(e: TlsConnectError) -> Error {
        match e {
            TlsConnectError::Net(c) => Error::Net(c),
            TlsConnectError::Tls(t) => Error::Tls(t),
        }
    }
}

/// The values of all headers called `name`.
fn headers<'a>(head: &'a str, name: &str) -> impl Iterator<Item = &'a str> {
    head.lines().skip(1).filter_map(move |l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    headers(head, name).next()
}

/// How requests name this system, also for `navigator.userAgent`. The beginning is what servers
/// expect of every browser.
pub fn user_agent() -> String {
    let arch = if cfg!(target_arch = "aarch64") { "aarch64" } else { "x86_64" };
    format!("Mozilla/5.0 (Ochre OS; {arch}) Ochre/{}", env!("CARGO_PKG_VERSION"))
}

/// GET `url`, following redirects (including from `http://` to `https://`, but not back).
/// Any status code is a successful response; check [`Response::status`].
pub fn get(url: &str) -> Result<Response, Error> {
    client::shared().send(&Request::get(url))
}

/// GET `url` for a file of up to `limit` bytes that goes to `take` in parts, with its whole size
/// where the server tells it. `take` returns whether to go on. Follows redirects like [`get`].
/// Returns the status; only the body of a 200 gets to `take`.
pub fn download(url: &str, limit: u64, take: &mut dyn FnMut(&[u8], Option<u64>) -> bool) -> Result<u32, Error> {
    let req = Request { limit: usize::try_from(limit).unwrap_or(usize::MAX), ..Request::get(url) };
    client::shared().stream(&req, take).map(|r| r.status)
}

/// One GET request, without following redirects.
pub fn get_once(u: &Url) -> Result<Response, Error> {
    client::shared().send(&Request { follow: false, ..Request::get(&format!("{u}")) })
}
