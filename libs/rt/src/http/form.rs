//! Bodies for forms.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// Content type of [`urlencoded`].
pub const URLENCODED: &str = "application/x-www-form-urlencoded";

/// Fields as `a=1&b=2`, for the body of a POST or the query of a GET.
pub fn urlencoded(fields: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (i, (k, v)) in fields.iter().enumerate() {
        if i > 0 {
            out.push('&');
        }
        encode(k, &mut out);
        out.push('=');
        encode(v, &mut out);
    }
    out
}

fn encode(s: &str, out: &mut String) {
    for b in lines(s).bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
}

/// Every line break as CRLF, as the HTML standard wants it.
fn lines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n").replace('\n', "\r\n")
}

/// Builds a `multipart/form-data` body, for forms with files.
pub struct Multipart {
    boundary: String,
    body: Vec<u8>,
}

impl Default for Multipart {
    fn default() -> Self {
        Self::new()
    }
}

impl Multipart {
    pub fn new() -> Multipart {
        // Random, so that no file can contain it on purpose.
        let mut r = [0u8; 16];
        crate::random_fill(&mut r);
        let boundary = r.iter().fold(String::from("----OchreFormBoundary"), |s, b| s + &format!("{b:02x}"));
        Multipart { boundary, body: Vec::new() }
    }

    pub fn text(&mut self, name: &str, value: &str) {
        self.part(&format!("name=\"{}\"", quoted(&lines(name))), None, lines(value).as_bytes());
    }

    pub fn file(&mut self, name: &str, file_name: &str, content_type: &str, data: &[u8]) {
        let kind = if content_type.is_empty() || content_type.contains(char::is_control) { "application/octet-stream" } else { content_type };
        self.part(&format!("name=\"{}\"; filename=\"{}\"", quoted(&lines(name)), quoted(file_name)), Some(kind), data);
    }

    fn part(&mut self, names: &str, kind: Option<&str>, data: &[u8]) {
        let kind = kind.map_or(String::new(), |k| format!("Content-Type: {k}\r\n"));
        self.body.extend_from_slice(format!("--{}\r\nContent-Disposition: form-data; {names}\r\n{kind}\r\n", self.boundary).as_bytes());
        self.body.extend_from_slice(data);
        self.body.extend_from_slice(b"\r\n");
    }

    /// The content type and the body.
    pub fn finish(mut self) -> (String, Vec<u8>) {
        self.body.extend_from_slice(format!("--{}--\r\n", self.boundary).as_bytes());
        (format!("multipart/form-data; boundary={}", self.boundary), self.body)
    }
}

/// A name must not end its line or its quotes.
fn quoted(s: &str) -> String {
    s.replace('"', "%22").replace('\r', "%0D").replace('\n', "%0A")
}
