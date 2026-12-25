//! A message as it is sent (RFC 5322 and MIME), taken apart. Anybody can send anything, so nothing
//! in here trusts what it reads: sizes, depth and counts have limits.

use crate::code::{clean, decode, from_base64, from_percent, from_quoted, is_shown, words};
use crate::html;

/// Parts in each other, and parts at all.
const DEEPEST: usize = 10;
const MOST_PARTS: usize = 200;
/// More text than this is cut off.
const MOST_TEXT: usize = 256 << 10;
const MOST_PEOPLE: usize = 1000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Address {
    pub name: String,
    pub mail: String,
}

impl Address {
    /// The name, or else the address.
    pub fn title(&self) -> &str {
        if self.name.is_empty() { &self.mail } else { &self.name }
    }

    pub fn full(&self) -> String {
        if self.name.is_empty() { self.mail.clone() } else { format!("{} <{}>", self.name, self.mail) }
    }
}

/// Something that came with the message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// What a list of messages needs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Head {
    pub from: Vec<Address>,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub reply_to: Vec<Address>,
    pub subject: String,
    /// Seconds since 1970.
    pub date: Option<i64>,
    pub id: String,
    /// The messages that this one belongs to.
    pub references: String,
    pub has_parts: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mail {
    pub head: Head,
    pub text: String,
    /// The text was made of HTML.
    pub from_html: bool,
    /// The text is longer than what is shown.
    pub is_cut: bool,
    pub parts: Vec<Part>,
}

type Fields = Vec<(String, Vec<u8>)>;

/// The fields of a header with their lines joined, and what comes after the header.
fn fields(raw: &[u8]) -> (Fields, &[u8]) {
    let (mut all, mut at) = (Fields::new(), 0);
    while at < raw.len() {
        let end = raw[at..].iter().position(|b| *b == b'\n').map_or(raw.len(), |n| at + n + 1);
        let line = raw[at..end].trim_ascii_end();
        at = end;
        if line.is_empty() {
            return (all, &raw[at..]);
        }
        if line[0] == b' ' || line[0] == b'\t' {
            if let Some((_, v)) = all.last_mut() {
                v.push(b' ');
                v.extend(line.trim_ascii());
            }
        } else if let Some(colon) = line.iter().position(|b| *b == b':') {
            let name = String::from_utf8_lossy(line[..colon].trim_ascii()).to_ascii_lowercase();
            all.push((name, line[colon + 1..].trim_ascii().to_vec()));
        }
    }
    (all, &[])
}

fn get<'a>(f: &'a Fields, name: &str) -> Option<&'a [u8]> {
    f.iter().find(|f| f.0 == name).map(|f| f.1.as_slice())
}

/// Splits at `sign` where it is not in quotes, brackets or a comment.
fn split(s: &str, sign: char) -> Vec<&str> {
    let (mut all, mut from, mut quoted, mut escaped, mut angle, mut round) = (Vec::new(), 0, false, false, false, 0);
    for (i, c) in s.char_indices() {
        if std::mem::take(&mut escaped) {
            continue;
        }
        match c {
            '\\' => escaped = quoted || round > 0,
            '"' if round == 0 => quoted = !quoted,
            _ if quoted => {}
            '(' => round += 1,
            ')' if round > 0 => round -= 1,
            _ if round > 0 => {}
            '<' => angle = true,
            '>' => angle = false,
            c if c == sign && !angle => {
                all.push(&s[from..i]);
                from = i + c.len_utf8();
            }
            _ => {}
        }
    }
    all.push(&s[from..]);
    all
}

/// Without quotes, backslashes and comments. The words of the last comment, too.
fn unquoted(s: &str) -> (String, String) {
    let (mut out, mut comment, mut quoted, mut escaped, mut round) = (String::new(), String::new(), false, false, 0);
    for c in s.chars() {
        let to = if round > 0 { &mut comment } else { &mut out };
        if std::mem::take(&mut escaped) {
            to.push(c);
            continue;
        }
        match c {
            '\\' if quoted || round > 0 => escaped = true,
            '"' if round == 0 => quoted = !quoted,
            '(' if !quoted => {
                if round == 0 {
                    comment.clear();
                }
                round += 1;
            }
            ')' if round > 0 => round -= 1,
            c => to.push(c),
        }
    }
    (out.trim().into(), comment.trim().into())
}

/// The people in a header, or in what the user has typed.
pub fn people(raw: &[u8]) -> Vec<Address> {
    let text = decode(raw, None);
    let mut all = Vec::new();
    // `Friends: a@b.c, d@e.f;` is a group.
    for one in split(&text, ';').into_iter().flat_map(|s| split(s, ',')) {
        let one = split(one, ':').pop().unwrap_or("").trim();
        if one.is_empty() || all.len() >= MOST_PEOPLE {
            continue;
        }
        let angle = one.rfind('<').and_then(|a| Some((a, a + one[a..].find('>')?)));
        let (name, mail) = match angle {
            Some((a, b)) => (unquoted(&one[..a]).0, one[a + 1..b].to_owned()),
            None => {
                let (mail, comment) = unquoted(one);
                (comment, mail)
            }
        };
        let mail = clean(&mail).replace(' ', "");
        let name = words(name.as_bytes());
        // A name that is another address only misleads.
        let name = if name.eq_ignore_ascii_case(&mail) { String::new() } else { name };
        if !mail.is_empty() || !name.is_empty() {
            all.push(Address { name, mail });
        }
    }
    all
}

/// Whether mail can go there. The server knows better; this finds slips.
pub fn is_address(s: &str) -> bool {
    let Some((user, host)) = s.rsplit_once('@') else { return false };
    let plain = |s: &str| !s.is_empty() && s.chars().all(|c| !c.is_whitespace() && !c.is_control() && !"<>(),;:\\\"[]@".contains(c));
    s.len() <= 254 && plain(user) && plain(host) && !host.starts_with('.') && !host.ends_with('.') && !host.contains("..")
}

/// The first word of a field and its parameters, such as `text/plain; charset=utf-8`.
fn parameters(raw: &[u8]) -> (String, Vec<(String, String)>) {
    let text = decode(raw, None);
    let mut all = split(&text, ';').into_iter();
    let main = unquoted(all.next().unwrap_or("")).0.to_ascii_lowercase();
    // `name*0*=utf-8''a%20` and `name*1=b`: pieces with a number, a star says that they are coded.
    let mut pieces: Vec<(String, u32, bool, String)> = Vec::new();
    for p in all.take(100) {
        let Some((key, value)) = p.split_once('=') else { continue };
        let key = key.trim().to_ascii_lowercase();
        let (key, coded) = key.strip_suffix('*').map_or((key.as_str(), false), |k| (k, true));
        let (key, number) = key.split_once('*').map_or((key, 0), |(k, n)| (k, n.parse().unwrap_or(0)));
        pieces.push((key.into(), number, coded, unquoted(value).0));
    }
    pieces.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
    let mut out: Vec<(String, String)> = Vec::new();
    for same in pieces.chunk_by(|a, b| a.0 == b.0) {
        let (mut bytes, mut charset) = (Vec::new(), None);
        for (i, (_, _, coded, value)) in same.iter().enumerate() {
            let mut value = value.as_str();
            if *coded {
                if i == 0
                    && let Some((c, rest)) = value.split_once('\'')
                {
                    charset = Some(c.to_owned());
                    value = rest.split_once('\'').map_or(rest, |r| r.1);
                }
                bytes.extend(from_percent(value.as_bytes()));
            } else {
                bytes.extend(value.as_bytes());
            }
        }
        // Many programs use encoded words here, although they should not.
        let value = if charset.is_some() { clean(&decode(&bytes, charset.as_deref())) } else { words(&bytes) };
        out.push((same[0].0.clone(), value));
    }
    (main, out)
}

fn parameter<'a>(all: &'a [(String, String)], name: &str) -> Option<&'a str> {
    all.iter().find(|p| p.0 == name).map(|p| p.1.as_str())
}

/// Days since 1970 of a date of the Gregorian calendar.
fn days(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let of_era = y - era * 400;
    let of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// `Thu, 24 Dec 2026 10:05:00 +0700 (ICT)`.
pub fn date(raw: &str) -> Option<i64> {
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let text = unquoted(raw).0.replace(',', " ").to_ascii_lowercase();
    let mut all = text.split_ascii_whitespace().skip_while(|w| !w.as_bytes()[0].is_ascii_digit());
    let day: i64 = all.next()?.parse().ok()?;
    let month = all.next().and_then(|m| MONTHS.iter().position(|n| m.starts_with(n)))? as i64 + 1;
    let year: i64 = all.next()?.parse().ok()?;
    let year = match year {
        0..50 => year + 2000,
        50..1000 => year + 1900,
        y => y,
    };
    let mut clock = all.next()?.split(':').map(|n| n.parse::<i64>().ok());
    let (h, m, s) = (clock.next()??, clock.next()??, clock.next().flatten().unwrap_or(0));
    if !(1..=31).contains(&day) || !(1900..10_000).contains(&year) || !(0..24).contains(&h) || !(0..60).contains(&m) || !(0..=60).contains(&s) {
        return None;
    }
    let zone = match all.next().unwrap_or("") {
        "est" | "cdt" => -5 * 3600,
        "edt" => -4 * 3600,
        "cst" | "mdt" => -6 * 3600,
        "mst" | "pdt" => -7 * 3600,
        "pst" => -8 * 3600,
        z if z.len() == 5 && z.is_ascii() => {
            let n: i64 = z[1..].parse().unwrap_or(0);
            let n = (n / 100 * 60 + n % 100) * 60;
            if z.starts_with('-') { -n } else { n }
        }
        _ => 0,
    };
    Some(days(year, month, day) * 86400 + h * 3600 + m * 60 + s - zone)
}

/// The identifiers of messages in a field, and nothing else.
fn ids(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    let good = |w: &&str| w.len() > 2 && w.len() < 500 && w.starts_with('<') && w.ends_with('>') && w.bytes().all(|b| b.is_ascii_graphic());
    let all: Vec<&str> = text.split_ascii_whitespace().filter(good).collect();
    // The first one and the newest ones are enough to find the others.
    let from = all.len().saturating_sub(20);
    all.iter().enumerate().filter(|(i, _)| *i == 0 || *i >= from).map(|w| *w.1).collect::<Vec<_>>().join(" ")
}

fn head_of(f: &Fields) -> Head {
    let who = |name: &str| get(f, name).map(people).unwrap_or_default();
    let kind = get(f, "content-type").map(|v| parameters(v).0).unwrap_or_default();
    let id = get(f, "message-id").map(ids).unwrap_or_default();
    let references = get(f, "references").or(get(f, "in-reply-to")).map(ids).unwrap_or_default();
    Head {
        from: who("from"),
        to: who("to"),
        cc: who("cc"),
        reply_to: who("reply-to"),
        subject: get(f, "subject").map(words).unwrap_or_default(),
        date: get(f, "date").and_then(|d| date(&String::from_utf8_lossy(d))),
        id: id.split(' ').next().unwrap_or("").into(),
        references,
        has_parts: kind == "multipart/mixed",
    }
}

/// Reads only a header.
pub fn head(raw: &[u8]) -> Head {
    head_of(&fields(raw).0)
}

/// A name for a file that cannot lead anywhere else.
pub fn file_name(s: &str) -> String {
    let s: String = clean(s).chars().map(|c| if "/\\:*?\"<>|".contains(c) { '_' } else { c }).collect();
    let s = s.trim_start_matches(['.', ' ']).trim_end_matches(['.', ' ']);
    // Not longer than file systems allow, and the ending stays.
    let (stem, ending) = s.rsplit_once('.').filter(|e| e.1.len() <= 12).map_or((s, String::new()), |(a, b)| (a, format!(".{b}")));
    let mut end = stem.len().min(180);
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    let name = format!("{}{ending}", &stem[..end]);
    if name.is_empty() { "file".into() } else { name }
}

#[derive(Default)]
struct Reader {
    text: String,
    from_html: bool,
    is_cut: bool,
    parts: Vec<Part>,
    count: usize,
}

impl Reader {
    fn add_text(&mut self, s: &str) {
        if s.trim().is_empty() {
            return;
        }
        if !self.text.is_empty() {
            self.text += "\n\n";
        }
        let mut end = s.len().min(MOST_TEXT.saturating_sub(self.text.len()));
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        self.is_cut |= end < s.len();
        self.text += &s[..end];
    }

    fn read(&mut self, raw: &[u8], depth: usize) {
        self.count += 1;
        if depth > DEEPEST || self.count > MOST_PARTS {
            self.is_cut = true;
            return;
        }
        let (f, body) = fields(raw);
        let (kind, about) = get(&f, "content-type").map(parameters).unwrap_or_default();
        let kind = if kind.contains('/') { kind } else { "text/plain".into() };
        if let (Some(sub), Some(mark)) = (kind.strip_prefix("multipart/"), parameter(&about, "boundary").filter(|b| !b.is_empty())) {
            let inside = between(body, mark.as_bytes());
            if sub == "alternative" {
                self.alternative(&inside, depth)
            } else {
                inside.iter().for_each(|p| self.read(p, depth + 1))
            }
            return;
        }
        let bytes = match get(&f, "content-transfer-encoding").map(|v| v.to_ascii_lowercase()).as_deref() {
            Some(b"base64") => from_base64(body),
            Some(b"quoted-printable") => from_quoted(body),
            _ => body.to_vec(),
        };
        let (place, more) = get(&f, "content-disposition").map(parameters).unwrap_or_default();
        let name = parameter(&more, "filename").or(parameter(&about, "name")).unwrap_or("");
        let is_text = matches!(kind.as_str(), "text/plain" | "text/html") && place != "attachment" && (name.is_empty() || place == "inline");
        if is_text {
            let text = decode(&bytes, parameter(&about, "charset"));
            if kind == "text/html" {
                let text = html::to_text(&text);
                self.from_html |= !text.is_empty();
                self.add_text(&text);
            } else {
                let text: String = text.replace("\r\n", "\n").chars().filter(|c| matches!(c, '\n' | '\t') || is_shown(*c)).collect();
                self.add_text(text.trim_end());
            }
            return;
        }
        let ending = kind.split('/').nth(1).unwrap_or("");
        let name = match (name, kind.as_str()) {
            ("", "message/rfc822") => format!("{}.eml", Some(head(&bytes).subject).filter(|s| !s.is_empty()).unwrap_or("message".into())),
            ("", _) if ending.len() <= 5 && ending.bytes().all(|b| b.is_ascii_alphanumeric()) => format!("file.{ending}"),
            (n, _) => n.into(),
        };
        self.parts.push(Part { name: file_name(&name), bytes });
    }

    /// The same in several forms: plain text if there is some, else what comes last.
    fn alternative(&mut self, all: &[&[u8]], depth: usize) {
        let mut tried = Vec::new();
        for p in all.iter().take(20) {
            let mut r = Reader { count: self.count, ..Default::default() };
            r.read(p, depth + 1);
            self.count = r.count;
            tried.push(r);
        }
        let plain = tried.iter().position(|r| !r.text.is_empty() && !r.from_html);
        let best = plain.or(tried.iter().rposition(|r| !r.text.is_empty()));
        for (i, r) in tried.into_iter().enumerate() {
            if Some(i) == best {
                self.add_text(&r.text);
                (self.from_html, self.is_cut) = (self.from_html || r.from_html, self.is_cut || r.is_cut);
            }
            // An invitation, or the pictures of the HTML.
            self.parts.extend(r.parts);
        }
    }
}

/// The parts between the lines `--mark`.
fn between<'a>(body: &'a [u8], mark: &[u8]) -> Vec<&'a [u8]> {
    let (mut all, mut from, mut at) = (Vec::new(), None, 0);
    while at < body.len() && all.len() <= MOST_PARTS {
        let end = body[at..].iter().position(|b| *b == b'\n').map_or(body.len(), |n| at + n + 1);
        let line = body[at..end].trim_ascii_end();
        if let Some(rest) = line.strip_prefix(b"--").and_then(|l| l.strip_prefix(mark))
            && (rest.is_empty() || rest == b"--")
        {
            if let Some(f) = from {
                // The end of the line before the mark belongs to the mark.
                let part: &[u8] = &body[f..at.max(f)];
                let part = part.strip_suffix(b"\n").unwrap_or(part);
                all.push(part.strip_suffix(b"\r").unwrap_or(part));
            }
            from = Some(end);
            if !rest.is_empty() {
                return all;
            }
        }
        at = end;
    }
    // The end is missing: what is there counts.
    if let Some(f) = from.filter(|f| *f < body.len()) {
        all.push(&body[f..]);
    }
    all
}

impl Mail {
    pub fn read(raw: &[u8]) -> Self {
        let mut r = Reader::default();
        r.read(raw, 0);
        let mut head = head(raw);
        head.has_parts = !r.parts.is_empty();
        Self { head, text: r.text, from_html: r.from_html, is_cut: r.is_cut, parts: r.parts }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn who(name: &str, mail: &str) -> Address {
        Address { name: name.into(), mail: mail.into() }
    }

    #[test]
    fn addresses() {
        let all = people(b"\"Doe, John\" <john@example.com>, jane@example.com (Jane D.), =?UTF-8?B?4LiB4LiC?= <k@example.com>");
        assert_eq!(all, [who("Doe, John", "john@example.com"), who("Jane D.", "jane@example.com"), who("กข", "k@example.com")]);
        assert_eq!(people(b"Friends: a@b.c, X <d@e.f>;, g@h.i"), [who("", "a@b.c"), who("X", "d@e.f"), who("", "g@h.i")]);
        assert_eq!(people(b"\"a \\\" b\" <x@y.z>"), [who("a \" b", "x@y.z")]);
        assert!(people(b" , ;, ").is_empty());
        assert_eq!(people(b"<<<>"), [who("<<", "")]);
        assert!(["a@b.c", "a.b+c@d-e.co.th", "ก@ข.ไทย"].iter().all(|a| is_address(a)));
        assert!(["", "a", "@b", "a@", "a b@c.d", "a@b@c", "a@b.c>\r\nRCPT TO:<x@y.z", "a@.b", "a@b..c", "a,b@c.d"].iter().all(|a| !is_address(a)));
    }

    #[test]
    fn dates() {
        // 2026-12-24 07:20 UTC.
        assert_eq!(date("Thu, 24 Dec 2026 14:20:00 +0700 (ICT)"), Some(1_798_096_800));
        assert_eq!(date("24 Dec 26 07:20 GMT"), Some(1_798_096_800));
        assert_eq!(date("Thu, 24 December 2026 02:20:00 EST"), Some(1_798_096_800));
        assert_eq!(date("1 Jan 1970 00:00:00 +0000"), Some(0));
        for wrong in
            ["", "yesterday", "32 Dec 2026 10:00", "1 Foo 2026 10:00", "1 Jan 2026", "1 Jan 2026 25:00", "1 Jan 99999999999 10:00", "1 Jan 2026 10:00:99"]
        {
            assert_eq!(date(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_thai_message() {
        let raw = b"From: =?windows-874?B?ysfRyrTV?= <a@example.com>\r\nTo: b@example.com\r\nSubject: =?TIS-620?Q?=CA=C7=D1=CA=B4=D5?=\r\n =?TIS-620?Q?=A1?=\r\nDate: Thu, 24 Dec 2026 14:20:00 +0700\r\nMessage-ID: <1@example.com>\r\nContent-Type: text/plain; charset=TIS-620\r\nContent-Transfer-Encoding: 8bit\r\n\r\n\xca\xc7\xd1\xca\xb4\xd5\r\n";
        let m = Mail::read(raw);
        assert_eq!((m.head.from[0].name.as_str(), m.head.subject.as_str(), m.text.as_str()), ("สวัสดี", "สวัสดีก", "สวัสดี"));
        assert_eq!((m.head.id.as_str(), m.head.date), ("<1@example.com>", Some(1_798_096_800)));
        assert!(!m.from_html && !m.is_cut && m.parts.is_empty());
    }

    #[test]
    fn parts() {
        let raw = "Content-Type: multipart/mixed; boundary=\"a b\"\r\n\r\nold programs see this\r\n--a b\r\nContent-Type: multipart/alternative; boundary=c\r\n\r\n--c\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n4Liq4Lin4Lix4Liq4LiU4Li1\r\n--c\r\nContent-Type: text/html\r\n\r\n<b>x</b>\r\n--c--\r\n--a b\r\nContent-Type: application/pdf; name=x.pdf\r\nContent-Disposition: attachment; filename*0*=utf-8''%E0%B8%81;\r\n filename*1*=%20b; filename*2=\".pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nAAEC\r\n--a b\r\nContent-Type: image/png\r\nContent-Disposition: inline\r\n\r\nPNG\r\n\r\n--a b--\r\nafter\r\n";
        let m = Mail::read(raw.as_bytes());
        assert_eq!(m.text, "สวัสดี");
        assert_eq!(m.parts, [Part { name: "ก b.pdf".into(), bytes: vec![0, 1, 2] }, Part { name: "file.png".into(), bytes: b"PNG\r\n".to_vec() }]);
        assert!(m.head.has_parts && !m.from_html);
    }

    #[test]
    fn only_html() {
        let m = Mail::read(b"Content-Type: multipart/alternative; boundary=c\n\n--c\nContent-Type: text/plain\n\n \n--c\nContent-Type: text/html; charset=utf-8\nContent-Transfer-Encoding: quoted-printable\n\n<p>=E0=B8=81 =\n<img src=3D'http://spy.example/x.gif'>b</p>\n--c--");
        assert_eq!((m.text.as_str(), m.from_html), ("ก b", true));
    }

    #[test]
    fn names_of_files() {
        for (given, name) in [
            ("../../etc/passwd", "_.._etc_passwd"),
            ("", "file"),
            ("...", "file"),
            ("a\u{202e}gpj.exe", "agpj.exe"),
            ("C:\\x.txt", "C__x.txt"),
            ("รายงาน.pdf", "รายงาน.pdf"),
        ] {
            assert_eq!(file_name(given), name);
        }
        let long = file_name(&format!("{}.pdf", "ก".repeat(500)));
        assert!(long.len() <= 200 && long.ends_with("ก.pdf"));
    }

    #[test]
    fn hostile() {
        assert_eq!(Mail::read(b""), Mail::default());
        // Parts in parts, without end.
        let deep: String = (0..500).map(|i| format!("Content-Type: multipart/mixed; boundary=b{i}\n\n--b{i}\n")).collect();
        assert!(Mail::read(deep.as_bytes()).is_cut);
        let many = format!("Content-Type: multipart/mixed; boundary=b\n\n{}", "--b\n\nx\n".repeat(5000));
        assert!(Mail::read(many.as_bytes()).text.len() < 2000);
        let long = format!("Content-Type: text/plain\n\n{}", "ก".repeat(MOST_TEXT));
        let m = Mail::read(long.as_bytes());
        assert!(m.is_cut && m.text.len() <= MOST_TEXT);
        for raw in [
            &b"Content-Type: multipart/mixed; boundary=\n\n--\n--\n"[..],
            b"Content-Type: multipart/mixed; boundary=b\n\n--b",
            b"Content-Type: ;;;=;\"\n\nx",
            b":\n:\n\n",
            b" x\n\ty\n\n",
            b"Content-Type: text/plain; charset*=''\n\n\xff",
        ] {
            Mail::read(raw);
        }
        // Every beginning of a message is a message.
        let raw = b"Content-Type: multipart/mixed; boundary=\"b\"\r\nSubject: =?utf-8?q?=E0?=\r\n\r\n--b\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n=E0=B8\r\n--b--";
        (0..raw.len()).for_each(|n| _ = Mail::read(&raw[..n]));
        assert!(people(&b"a@b.c,".repeat(5000)).len() <= MOST_PEOPLE);
        let refs = ids(&b"<1@a> evil\r\nBcc:x ".repeat(100));
        assert!(!refs.contains("evil") && refs.split(' ').count() == 21);
    }
}
