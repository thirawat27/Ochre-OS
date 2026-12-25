//! Writes a message (RFC 5322 and MIME).

use crate::code::{base64, clean, to_words};
use crate::message::{Address, Head, Mail, file_name};

/// Servers take no more in most cases.
pub const MOST_BYTES: u64 = 25 << 20;

/// A message that is to be sent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Letter {
    pub from: Address,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    /// They get it, and nobody else learns that.
    pub bcc: Vec<Address>,
    pub subject: String,
    pub text: String,
    pub answers: String,
    pub references: String,
    /// Names of files and what is in them.
    pub files: Vec<(String, Vec<u8>)>,
}

/// Base64 in lines.
fn lines(bytes: &[u8]) -> String {
    let all = base64(bytes);
    let mut out = String::with_capacity(all.len() + all.len() / 38 + 2);
    let mut rest = all.as_str();
    while !rest.is_empty() {
        let (line, next) = rest.split_at(rest.len().min(76));
        out += line;
        out += "\r\n";
        rest = next;
    }
    out
}

fn person(a: &Address) -> String {
    let name = clean(&a.name);
    if name.is_empty() {
        return a.mail.clone();
    }
    let is_plain = name.bytes().all(|b| b.is_ascii_alphanumeric() || b" !#$%&'*+-/=?^_`{|}~".contains(&b)) && !name.contains("=?");
    let name = if is_plain {
        name
    } else if name.is_ascii() && !name.contains("=?") {
        format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        to_words(&name)
    };
    format!("{name} <{}>", a.mail)
}

fn people(all: &[Address]) -> String {
    all.iter().map(person).collect::<Vec<_>>().join(",\r\n ")
}

/// `Thu, 24 Dec 2026 07:20:00 +0000`. In world time: the zone would tell where the user is.
fn date(unix: u64) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let (y, m, d, h, min, s) = rt::time::civil(unix);
    format!("{}, {d} {} {y} {h:02}:{min:02}:{s:02} +0000", DAYS[(unix / 86400 % 7) as usize], MONTHS[m as usize - 1])
}

/// The name of a file for a header.
fn named(name: &str) -> String {
    let name = file_name(name);
    let coded: String =
        name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    if coded == name { format!("filename=\"{name}\"") } else { format!("filename*=UTF-8''{coded}") }
}

fn body(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n").replace('\n', "\r\n");
    let is_plain = text.is_ascii() && text.lines().all(|l| l.len() <= 900);
    let (how, text) = if is_plain { ("7bit", text + "\r\n") } else { ("base64", lines(text.as_bytes())) };
    format!("Content-Type: text/plain; charset=UTF-8\r\nContent-Transfer-Encoding: {how}\r\n\r\n{text}")
}

/// The message as bytes. `random` makes its identifier and the marks between its parts.
pub fn write(l: &Letter, now: u64, random: [u8; 16]) -> Vec<u8> {
    let unique: String = random.iter().map(|b| format!("{b:02x}")).collect();
    let host = l.from.mail.rsplit_once('@').map_or("localhost", |a| a.1);
    let mut out = format!("Date: {}\r\nFrom: {}\r\n", date(now), person(&l.from));
    if l.to.is_empty() && l.cc.is_empty() {
        out += "To: undisclosed-recipients:;\r\n";
    }
    for (name, all) in [("To", &l.to), ("Cc", &l.cc)] {
        if !all.is_empty() {
            out += &format!("{name}: {}\r\n", people(all));
        }
    }
    out += &format!("Subject: {}\r\nMessage-ID: <{unique}@{host}>\r\n", to_words(&l.subject));
    if !l.answers.is_empty() {
        out += &format!("In-Reply-To: {}\r\n", clean(&l.answers));
        out += &format!("References: {}\r\n", clean(&format!("{} {}", l.references, l.answers)).replace(' ', "\r\n "));
    }
    out += "MIME-Version: 1.0\r\n";
    if l.files.is_empty() {
        return (out + &body(&l.text)).into_bytes();
    }
    out += &format!("Content-Type: multipart/mixed; boundary=\"{unique}\"\r\n\r\n--{unique}\r\n{}", body(&l.text));
    for (name, bytes) in &l.files {
        out += &format!(
            "--{unique}\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; {}\r\nContent-Transfer-Encoding: base64\r\n\r\n",
            named(name)
        );
        out += &lines(bytes);
    }
    out += &format!("--{unique}--\r\n");
    out.into_bytes()
}

fn titled(sign: &str, others: &[&str], subject: &str) -> String {
    let low = subject.to_lowercase();
    if others.iter().any(|o| low.starts_with(o)) { subject.into() } else { format!("{sign} {subject}").trim_end().into() }
}

fn quoted(text: &str) -> String {
    text.lines().map(|l| if l.is_empty() || l.starts_with('>') { format!(">{l}\n") } else { format!("> {l}\n") }).collect()
}

/// An answer, to all that the message went to or only to who has written it. `when` is its date as
/// the user reads it.
pub fn reply(m: &Mail, me: &Address, all: bool, intro: &str) -> Letter {
    let h: &Head = &m.head;
    let is_me = |a: &Address| a.mail.eq_ignore_ascii_case(&me.mail);
    let mut to = if h.reply_to.is_empty() { h.from.clone() } else { h.reply_to.clone() };
    if to.iter().all(is_me) && !h.to.is_empty() {
        // One goes on with what one has written oneself.
        to = h.to.clone();
    }
    let mut cc = Vec::new();
    if all {
        for a in h.to.iter().chain(&h.cc) {
            if !is_me(a) && !to.iter().chain(&cc).any(|o: &Address| o.mail.eq_ignore_ascii_case(&a.mail)) {
                cc.push(a.clone());
            }
        }
    }
    Letter {
        from: me.clone(),
        to,
        cc,
        subject: titled("Re:", &["re:", "ตอบกลับ:", "aw:", "sv:"], &h.subject),
        text: format!("\n\n{intro}\n{}", quoted(&m.text)),
        answers: h.id.clone(),
        references: h.references.clone(),
        ..Default::default()
    }
}

/// The message for somebody else, with its files. `intro` tells who has written it.
pub fn forward(m: &Mail, me: &Address, intro: &str) -> Letter {
    Letter {
        from: me.clone(),
        subject: titled("Fwd:", &["fwd:", "fw:", "ส่งต่อ:"], &m.head.subject),
        text: format!("\n\n{intro}\n\n{}", m.text),
        files: m.parts.iter().map(|p| (p.name.clone(), p.bytes.clone())).collect(),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message;

    fn who(name: &str, mail: &str) -> Address {
        Address { name: name.into(), mail: mail.into() }
    }

    fn letter() -> Letter {
        Letter {
            from: who("ฉัน", "me@example.com"),
            to: vec![who("Doe, \"J\"", "john@example.com"), who("", "k@example.com")],
            cc: vec![who("สมชาย ใจดี นามสกุลยาวมากๆ เพื่อทดสอบการตัดบรรทัด", "s@example.com")],
            bcc: vec![who("", "hidden@example.com")],
            subject: "สวัสดีครับ".into(),
            text: "สวัสดี\nline two\n.\n".into(),
            files: vec![("รายงาน.pdf".into(), vec![0, 1, 2, 255]), ("a.txt".into(), b"x".repeat(200))],
            ..Default::default()
        }
    }

    #[test]
    fn what_is_written_can_be_read() {
        let l = letter();
        let raw = write(&l, 1_798_096_800, [7; 16]);
        let m = Mail::read(&raw);
        assert_eq!((&m.head.from[0], &m.head.to, &m.head.cc), (&l.from, &l.to, &l.cc));
        assert_eq!((m.head.subject.as_str(), m.text.as_str(), m.head.date), ("สวัสดีครับ", "สวัสดี\nline two\n.", Some(1_798_096_800)));
        assert_eq!(m.parts.iter().map(|p| (p.name.clone(), p.bytes.clone())).collect::<Vec<_>>(), l.files);
        let text = String::from_utf8(raw).unwrap();
        assert!(text.is_ascii() && !text.contains("hidden@"));
        assert!(text.split("\r\n").all(|l| l.len() <= 998 && !l.contains(['\r', '\n'])));
        assert!(text.starts_with("Date: Thu, 24 Dec 2026 07:20:00 +0000\r\n"));
    }

    #[test]
    fn no_field_can_be_smuggled_in() {
        let l = Letter {
            from: who("a\r\nBcc: x@y.z", "me@example.com"),
            subject: "a\r\nBcc: x@y.z\r\n\r\nbody".into(),
            answers: "<1@a>\r\nX: y".into(),
            files: vec![("a\"\r\nX: y.txt".into(), vec![])],
            ..letter()
        };
        let raw = String::from_utf8(write(&l, 0, [0; 16])).unwrap();
        assert!(raw.split("\r\n").all(|l| !l.starts_with("Bcc") && !l.starts_with("X:")), "{raw}");
        assert_eq!(message::head(raw.as_bytes()).subject, "a  Bcc: x@y.z    body");
    }

    #[test]
    fn answers() {
        let mut m = Mail::read(b"From: A <a@example.com>\nTo: me@example.com, b@example.com\nCc: c@example.com, A@example.com\nSubject: Hi\nMessage-ID: <2@x>\nReferences: <1@x>\n\none\n> two\n");
        let me = who("", "ME@example.com");
        let r = reply(&m, &me, true, "A:");
        assert_eq!((r.to.len(), r.cc.iter().map(|a| a.mail.as_str()).collect::<Vec<_>>()), (1, vec!["b@example.com", "c@example.com"]));
        assert_eq!((r.subject.as_str(), r.text.as_str()), ("Re: Hi", "\n\nA:\n> one\n>> two\n"));
        let raw = String::from_utf8(write(&r, 0, [0; 16])).unwrap();
        assert!(raw.contains("In-Reply-To: <2@x>\r\nReferences: <1@x>\r\n <2@x>\r\n"));
        m.head.subject = "RE: Hi".into();
        assert_eq!(reply(&m, &me, false, "").subject, "RE: Hi");
        assert!(reply(&m, &me, false, "").cc.is_empty());
        // An answer to what one has sent goes to the same people.
        assert_eq!(reply(&m, &who("", "a@example.com"), false, "").to.len(), 2);
        m.parts.push(message::Part { name: "x".into(), bytes: vec![1] });
        let f = forward(&m, &me, "from A");
        assert_eq!((f.subject.as_str(), f.files.len(), f.to.len(), f.answers.as_str()), ("Fwd: RE: Hi", 1, 0, ""));
    }
}
