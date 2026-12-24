//! Text in the encodings of the web (WHATWG Encoding Standard): `windows-874` / `TIS-620`,
//! `windows-1252`, UTF-16, `Shift_JIS` and the others.

use alloc::string::String;

use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_874, WINDOWS_1252, X_USER_DEFINED};

/// How far into a page its encoding is looked for.
const PRESCAN: usize = 1024;

/// The text of a page: its encoding comes from a byte order mark, the `Content-Type` header or a
/// `<meta>`, in this order.
pub fn page(body: &[u8], content_type: Option<&str>) -> String {
    decode(body, content_type, || meta(&body[..body.len().min(PRESCAN)]))
}

/// The text of a style sheet or a script. A style sheet may name its encoding in `@charset`.
pub fn text(body: &[u8], content_type: Option<&str>) -> String {
    decode(body, content_type, || {
        let rest = body.strip_prefix(b"@charset \"")?;
        let end = rest.iter().take(64).position(|&b| b == b'"')?;
        in_ascii(&rest[..end])
    })
}

fn decode(body: &[u8], content_type: Option<&str>, inside: impl FnOnce() -> Option<&'static Encoding>) -> String {
    let named = || content_type.and_then(|c| label(c.as_bytes())).and_then(Encoding::for_label);
    // The byte order mark wins over what is given here.
    let e = named().or_else(inside).unwrap_or_else(|| {
        if core::str::from_utf8(body).is_ok() {
            UTF_8
        } else if crate::config_get(abi::config::LANGUAGE) == 1 {
            // Old Thai pages often do not say what they are.
            WINDOWS_874
        } else {
            WINDOWS_1252
        }
    });
    e.decode(body).0.into_owned()
}

/// An encoding named in text that was itself read as ASCII, so it cannot be UTF-16.
fn in_ascii(name: &[u8]) -> Option<&'static Encoding> {
    let e = Encoding::for_label(name)?;
    Some(if e == UTF_16LE || e == UTF_16BE {
        UTF_8
    } else if e == X_USER_DEFINED {
        WINDOWS_1252
    } else {
        e
    })
}

/// The value after `charset=`.
fn label(s: &[u8]) -> Option<&[u8]> {
    let mut from = 0;
    loop {
        from += s[from..].windows(7).position(|w| w.eq_ignore_ascii_case(b"charset"))? + 7;
        let Some(v) = s[from..].trim_ascii_start().strip_prefix(b"=") else { continue };
        let v = v.trim_ascii_start();
        let (v, quote) = match v.first()? {
            q @ (b'"' | b'\'') => (&v[1..], Some(*q)),
            _ => (v, None),
        };
        let ends = |b: &u8| quote.map_or_else(|| b.is_ascii_whitespace() || matches!(b, b';' | b'"' | b'\'' | b'>' | b'/'), |q| *b == q);
        return Some(&v[..v.iter().position(ends).unwrap_or(v.len())]);
    }
}

/// The encoding that a `<meta>` near the start of a page names.
fn meta(mut s: &[u8]) -> Option<&'static Encoding> {
    while let Some(i) = s.iter().position(|&b| b == b'<') {
        s = &s[i..];
        if s.starts_with(b"<!--") {
            // Not one that is commented out.
            s = &s[s.windows(3).skip(2).position(|w| w == b"-->")? + 5..];
        } else if s.len() > 5 && s[..5].eq_ignore_ascii_case(b"<meta") && (s[5].is_ascii_whitespace() || s[5] == b'/') {
            let end = s.iter().position(|&b| b == b'>').unwrap_or(s.len());
            if let Some(e) = label(&s[..end]).and_then(in_ascii) {
                return Some(e);
            }
            s = &s[end..];
        } else {
            s = &s[1..];
        }
    }
    None
}
