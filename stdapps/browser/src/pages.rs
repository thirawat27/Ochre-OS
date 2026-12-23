//! Pages the Browser writes itself for what cannot be loaded, and the addresses of its own
//! screens. Built on the UI thread (they use `tr`).

use alovira::tr;

use crate::net::{FetchError, FetchOutcome, Security, esc};

/// Address of the start page.
pub const HOME: &str = "about:home";

/// A document ready to show: the final URL, its HTML and how it was loaded.
pub struct Doc {
    pub url: String,
    pub html: String,
    pub sec: Security,
    /// A page the server (or a file) gave, not one the Browser wrote: it
    /// goes into the history.
    pub ok: bool,
}

/// The other screens.
pub const HISTORY_URL: &str = "about:history";
pub const BOOKMARKS_URL: &str = "about:bookmarks";
pub const DOWNLOADS_URL: &str = "about:downloads";

pub fn error_page(url: &str, msg: &str) -> String {
    format!(
        "<title>{}</title><h1>{}</h1><p>{}</p><pre>{}</pre><p><a href=\"about:home\">{}</a></p>",
        tr("Cannot open page"),
        tr("This page can't be reached"),
        msg,
        esc(url),
        tr("Go to the start page")
    )
}

/// The warning shown instead of a site whose certificate failed verification.
pub fn cert_error_page(url: &str, kind: rt::net::TlsErrorKind, detail: &str) -> String {
    use rt::net::TlsErrorKind as K;
    let why = match kind {
        K::CertUntrusted => tr("The certificate is not trusted: it was not issued by a certificate authority this computer trusts (it may be self-signed)."),
        K::CertExpired => tr("The certificate has expired."),
        K::CertNotYetValid => tr("The certificate is not valid yet. Check that the date and time are correct."),
        K::CertNameMismatch => tr("The certificate was issued for a different site (name mismatch)."),
        K::NoClock => tr("The system clock is not set, so the certificate cannot be checked."),
        _ => tr("The certificate is invalid."),
    };
    // Only an unknown issuer can be fixed by trusting another authority.
    let hint = if kind == K::CertUntrusted {
        format!(
            "<p>{}</p>",
            tr("If this is your own server with a private certificate authority, copy the authority's certificate (.pem) to /home/certs and reload.")
        )
    } else {
        String::new()
    };
    format!(
        "<title>{}</title><h1>{}</h1><p><b>{}</b></p><p>{}</p><pre>{}\n{}</pre>{}<p><a href=\"about:home\">{}</a></p>",
        tr("Not secure"),
        tr("Your connection is not secure"),
        why,
        tr("Someone may be trying to impersonate the site, so Ochre did not load it."),
        esc(url),
        esc(detail),
        hint,
        tr("Go to the start page")
    )
}

/// Whether it is the address of a screen of the Browser, not of a page.
pub fn is_own(url: &str) -> bool {
    matches!(url, HOME | HISTORY_URL | BOOKMARKS_URL | DOWNLOADS_URL)
}

/// The title of a screen of the Browser.
pub fn own_title(url: &str) -> &'static str {
    tr(match url {
        HISTORY_URL => "History",
        BOOKMARKS_URL => "Bookmarks",
        DOWNLOADS_URL => "Downloads",
        _ => "New tab",
    })
}

fn log_loaded(url: &str, sec: Security) {
    match sec {
        Security::Secure(i) => rt::println!("browser: loaded {} (secure, {}, {})", url, i.version, i.suite),
        Security::Local => {}
        _ => rt::println!("browser: loaded {} (not secure)", url),
    }
}

/// What to show for a fetch: the page, or a page explaining the failure.
pub fn from_outcome(o: FetchOutcome) -> Doc {
    match o {
        FetchOutcome::Page { url, mut html, sec, google_fallback } => {
            if google_fallback {
                let note = format!("<p><i>{}</i></p>", esc(tr("Google gives this browser no results. These are from DuckDuckGo.")));
                html.insert_str(0, &note);
            }
            log_loaded(&url, sec);
            Doc { url, html, sec, ok: true }
        }
        FetchOutcome::Download { url, .. } => {
            Doc { url: url.clone(), html: error_page(&url, &esc(tr("This file was downloaded."))), sec: Security::Local, ok: false }
        }
        FetchOutcome::CertError { url, kind, detail } => {
            let html = cert_error_page(&url, kind, &detail);
            Doc { url, html, sec: Security::Broken, ok: false }
        }
        FetchOutcome::Failed { url, error, sec } => {
            // An error status still came from the server: it loaded.
            if let FetchError::Status(_) = error {
                log_loaded(&url, sec);
            }
            let msg = match error {
                FetchError::Incompatible(d) => {
                    format!("{} ({})", tr("A secure connection could not be set up: the server does not support a compatible protocol version or cipher."), d)
                }
                FetchError::Tls(d) => format!("{} ({})", tr("The secure connection failed."), d),
                FetchError::BadUrl => tr("The address is not valid.").to_string(),
                FetchError::TooManyRedirects => tr("Too many redirects.").to_string(),
                FetchError::NoNetwork => tr("No network connection.").to_string(),
                FetchError::TimedOut => tr("The connection timed out.").to_string(),
                FetchError::Refused => tr("The server refused the connection.").to_string(),
                FetchError::Net(x) => format!("{} ({})", tr("Network error"), abi::err::name(x)),
                FetchError::Status(s) => format!("HTTP {}", s),
                FetchError::File(e) => abi::err::name(e).to_string(),
                FetchError::Other(d) => d,
            };
            let html = error_page(&url, &esc(&msg));
            Doc { url, html, sec, ok: false }
        }
    }
}
