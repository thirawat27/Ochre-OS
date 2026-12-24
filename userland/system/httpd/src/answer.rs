//! What a request gets.

use std::fs::{self, File};
use std::io::{Seek, SeekFrom};
use std::path::Path;
use std::time::UNIX_EPOCH;

use crate::date;
use crate::request::{self, Request, Status};

/// A folder with more files is listed up to here.
const MOST_LISTED: usize = 1000;

pub enum Body {
    Text(String),
    /// So many bytes from where the file stands.
    File(File, u64),
}

impl Body {
    pub fn size(&self) -> u64 {
        match self {
            Body::Text(t) => t.len() as u64,
            Body::File(_, n) => *n,
        }
    }
}

pub struct Answer {
    pub status: Status,
    /// Header lines of this answer only.
    more: String,
    pub body: Body,
}

pub fn to(r: &Request, root: &Path, list: bool) -> Answer {
    find(r, root, list).unwrap_or_else(refuse)
}

/// The answer that something is wrong.
pub fn refuse(status: Status) -> Answer {
    let text = format!("<!doctype html><title>{status}</title><h1>{status} {}</h1>\n", name(status));
    let mut more = String::from("Content-Type: text/html; charset=utf-8\r\n");
    if status == 405 {
        more += "Allow: GET, HEAD\r\n";
    }
    Answer { status, more, body: Body::Text(text) }
}

impl Answer {
    pub fn head(&self, keep: bool, now: u64) -> String {
        // Without a body there is no length either, and the client knows that.
        let length = if self.status == 304 { String::new() } else { format!("Content-Length: {}\r\n", self.body.size()) };
        format!(
            "HTTP/1.1 {} {}\r\nDate: {}\r\nServer: ochre\r\n{length}{}X-Content-Type-Options: nosniff\r\nConnection: {}\r\n\r\n",
            self.status,
            name(self.status),
            date::show(now),
            self.more,
            if keep { "keep-alive" } else { "close" }
        )
    }
}

fn name(status: Status) -> &'static str {
    match status {
        200 => "OK",
        206 => "Partial Content",
        301 => "Moved Permanently",
        304 => "Not Modified",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        414 => "URI Too Long",
        416 => "Range Not Satisfiable",
        431 => "Request Header Fields Too Large",
        505 => "HTTP Version Not Supported",
        _ => "Internal Server Error",
    }
}

fn find(r: &Request, root: &Path, list: bool) -> Result<Answer, Status> {
    let mut path = root.to_path_buf();
    let mut is_folder = true;
    for part in &r.path {
        path.push(part);
        // Links are not followed: they may lead out of the folder.
        let st = fs::symlink_metadata(&path).map_err(|_| 404u16)?;
        if st.is_symlink() || !(st.is_dir() || st.is_file()) {
            return Err(404);
        }
        is_folder = st.is_dir();
    }
    if !is_folder {
        return if r.folder { Err(404) } else { file(r, &path) };
    }
    if !r.folder {
        let to: String = r.path.iter().map(|p| format!("/{}", encode(p))).collect();
        let more = format!("Location: {to}/\r\n");
        return Ok(Answer { status: 301, more, body: Body::Text(String::new()) });
    }
    let index = path.join("index.html");
    match fs::symlink_metadata(&index) {
        Ok(st) if st.is_file() => file(r, &index),
        _ if list => listing(&path, r.path.is_empty()),
        _ => Err(403),
    }
}

fn file(r: &Request, path: &Path) -> Result<Answer, Status> {
    let mut f = File::open(path).map_err(|e| if e.kind() == std::io::ErrorKind::PermissionDenied { 403 } else { 404u16 })?;
    let st = f.metadata().map_err(|_| 500u16)?;
    let changed = st.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    let size = st.len();
    let mut more = format!("Last-Modified: {}\r\n", date::show(changed));
    if r.since.as_deref().and_then(date::read).is_some_and(|t| changed <= t) {
        return Ok(Answer { status: 304, more, body: Body::Text(String::new()) });
    }
    let part = match r.range.as_deref().map_or(Ok(None), |h| request::range(h, size)) {
        Ok(part) => part,
        Err(status) => {
            let mut a = refuse(status);
            a.more += &format!("Content-Range: bytes */{size}\r\n");
            return Ok(a);
        }
    };
    more += &format!("Content-Type: {}\r\nAccept-Ranges: bytes\r\n", kind(path));
    let Some((from, n)) = part else { return Ok(Answer { status: 200, more, body: Body::File(f, size) }) };
    f.seek(SeekFrom::Start(from)).map_err(|_| 500u16)?;
    more += &format!("Content-Range: bytes {from}-{}/{size}\r\n", from + n - 1);
    Ok(Answer { status: 206, more, body: Body::File(f, n) })
}

fn listing(folder: &Path, top: bool) -> Result<Answer, Status> {
    let mut names = Vec::new();
    for e in fs::read_dir(folder).map_err(|_| 403u16)?.flatten() {
        // What would not be given is not shown.
        if let (Ok(name), Ok(kind)) = (e.file_name().into_string(), e.file_type())
            && !name.starts_with('.')
            && !name.contains(|c: char| c.is_control() || c == '\\')
            && (kind.is_dir() || kind.is_file())
        {
            names.push(if kind.is_dir() { name + "/" } else { name });
        }
        if names.len() == MOST_LISTED {
            break;
        }
    }
    names.sort();
    let mut text = String::from("<!doctype html><meta charset=utf-8><title>Files</title><ul>\n");
    if !top {
        text += "<li><a href=\"../\">../</a>\n";
    }
    for n in names {
        // Without `./`, a name with a colon would be an address of its own.
        text += &format!("<li><a href=\"./{}\">{}</a>\n", encode(&n), escape(&n));
    }
    text += "</ul>\n";
    Ok(Answer { status: 200, more: "Content-Type: text/html; charset=utf-8\r\n".into(), body: Body::Text(text) })
}

/// For an address. Slashes stay.
fn encode(s: &str) -> String {
    let one = |b: u8| if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") };
    s.bytes().map(one).collect()
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn kind(path: &Path) -> &'static str {
    let end = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match end.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" => "application/json",
        "txt" | "md" | "log" => "text/plain; charset=utf-8",
        "xml" => "application/xml",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "wasm" => "application/wasm",
        "pdf" => "application/pdf",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "zip" => "application/zip",
        "gz" => "application/gzip",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::path::PathBuf;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let root = std::env::temp_dir().join(format!("ochre-httpd-{name}-{}", std::process::id()));
            fs::create_dir_all(root.join("sub/empty")).unwrap();
            fs::write(root.join("index.html"), "<p>hi").unwrap();
            fs::write(root.join("a b&c.txt"), "0123456789").unwrap();
            fs::write(root.join(".secret"), "no").unwrap();
            fs::write(root.join("sub/x.PNG"), "").unwrap();
            Folder(root)
        }

        fn get(&self, target: &str, headers: &str, list: bool) -> (u16, String, String) {
            let text = format!("GET {target} HTTP/1.1\r\nHost: x\r\n{headers}\r\n");
            let a = match request::read(text.as_bytes()) {
                Ok(r) => to(&r.unwrap().0, &self.0, list),
                Err(status) => refuse(status),
            };
            let head = a.head(true, 0);
            let mut body = String::new();
            match a.body {
                Body::Text(t) => body = t,
                Body::File(f, n) => _ = f.take(n).read_to_string(&mut body).unwrap(),
            }
            (a.status, head, body)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn files_and_folders() {
        let f = Folder::new("files");
        let (status, head, body) = f.get("/", "", false);
        assert!(status == 200 && body == "<p>hi" && head.contains("Content-Length: 5\r\n") && head.contains("text/html"));
        assert!(head.starts_with("HTTP/1.1 200 OK\r\n") && head.ends_with("\r\n\r\n") && head.matches("\r\n\r\n").count() == 1);
        assert_eq!(f.get("/a%20b&c.txt", "", false).2, "0123456789");
        assert!(f.get("/sub/x.PNG", "", false).1.contains("image/png"));
        let (status, head, _) = f.get("/sub", "", false);
        assert!(status == 301 && head.contains("Location: /sub/\r\n"));
        for (target, status) in [("/none", 404), ("/index.html/", 404), ("/index.html/x", 404), ("/sub/", 403), ("/.secret", 404), ("/../x", 400)] {
            assert_eq!(f.get(target, "", false).0, status, "{target}");
        }
        assert!(refuse(405).head(false, 0).contains("Allow: GET, HEAD\r\n"));
    }

    #[test]
    fn parts_and_dates() {
        let f = Folder::new("parts");
        let (status, head, body) = f.get("/a%20b&c.txt", "Range: bytes=2-4\r\n", false);
        assert!(status == 206 && body == "234" && head.contains("Content-Range: bytes 2-4/10\r\n") && head.contains("Content-Length: 3\r\n"));
        let (status, head, _) = f.get("/a%20b&c.txt", "Range: bytes=10-\r\n", false);
        assert!(status == 416 && head.contains("Content-Range: bytes */10\r\n"));
        let (_, head, _) = f.get("/", "", false);
        let changed = head.lines().find_map(|l| l.strip_prefix("Last-Modified: ")).unwrap().to_owned();
        let (status, head, body) = f.get("/", &format!("If-Modified-Since: {changed}\r\n"), false);
        assert!(status == 304 && body.is_empty() && !head.contains("Content-Length"));
        for old in ["Thu, 01 Jan 1970 00:00:00 GMT", "nonsense"] {
            assert_eq!(f.get("/", &format!("If-Modified-Since: {old}\r\n"), false).0, 200);
        }
    }

    #[test]
    fn listings() {
        let f = Folder::new("list");
        fs::remove_file(f.0.join("index.html")).unwrap();
        assert_eq!(f.get("/", "", false).0, 403);
        let (status, _, body) = f.get("/", "", true);
        assert!(status == 200 && !body.contains("secret") && !body.contains("../"));
        assert!(body.contains("<a href=\"./a%20b%26c.txt\">a b&amp;c.txt</a>") && body.contains("./sub/"));
        assert!(f.get("/sub/", "", true).2.contains("../"));
    }
}
