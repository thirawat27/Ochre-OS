//! Reads vCard files of versions 2.1, 3.0 and 4.0, and writes version 3.0, which nearly every phone
//! and mail program can read.

use crate::person::{Birthday, Person};

/// Larger files are not read.
pub const MOST: u64 = 32 << 20;

/// Puts lines together again that were folded: the next one begins with a space, or the one before
/// ends in `=` in the old encoding.
fn unfold(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for l in text.lines() {
        match lines.last_mut() {
            Some(last) if l.starts_with([' ', '\t']) => last.push_str(&l[1..]),
            Some(last) if last.ends_with('=') && is_quoted(last) => {
                last.pop();
                last.push_str(l);
            }
            _ => lines.push(l.into()),
        }
    }
    lines
}

fn is_quoted(line: &str) -> bool {
    line.split(':').next().is_some_and(|head| head.to_ascii_uppercase().contains("QUOTED-PRINTABLE"))
}

/// `=E0=B8` as the bytes that it stands for.
fn unquote(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = b.get(i + 1..i + 3).filter(|_| b[i] == b'=').and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The parts of a value between semicolons, without the signs that protect others.
fn parts(value: &str) -> Vec<String> {
    let mut all = vec![String::new()];
    let mut letters = value.chars();
    while let Some(c) = letters.next() {
        let last = all.len() - 1;
        match c {
            ';' => all.push(String::new()),
            '\\' => match letters.next() {
                Some('n' | 'N') => all[last].push('\n'),
                Some(c) => all[last].push(c),
                None => {}
            },
            c => all[last].push(c),
        }
    }
    all
}

fn joined(parts: &[String], order: &[usize], between: &str) -> String {
    order.iter().filter_map(|i| parts.get(*i)).map(|s| s.trim()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(between)
}

/// The people in a file. Those without a name, a number and a mail address are left out.
pub fn read(text: &str) -> Vec<Person> {
    let mut all = Vec::new();
    let mut now: Option<Person> = None;
    let mut parted = String::new();
    for l in unfold(text.trim_start_matches('\u{feff}')) {
        let Some((head, value)) = l.split_once(':') else { continue };
        let value = if is_quoted(&l) { unquote(value) } else { value.into() };
        // "item1.TEL;TYPE=CELL" is a number too.
        let name = head.split(';').next().unwrap_or("");
        let name = name.rsplit('.').next().unwrap_or("").to_ascii_uppercase();
        let kind = value.trim();
        match (name.as_str(), &mut now) {
            ("BEGIN", _) if kind.eq_ignore_ascii_case("vcard") => (now, parted) = (Some(Person::default()), String::new()),
            ("END", _) if kind.eq_ignore_ascii_case("vcard") => {
                if let Some(mut p) = now.take() {
                    if p.name.trim().is_empty() {
                        p.name = std::mem::take(&mut parted);
                    }
                    let mut p = p.cleaned();
                    // Cards need a name, so those without one have a number or a company there.
                    let nameless = Person { name: String::new(), ..p.clone() };
                    if nameless.title() == p.name {
                        p = nameless;
                    }
                    if !p.title().is_empty() {
                        all.push(p);
                    }
                }
            }
            (_, None) => {}
            ("FN", Some(p)) => p.name = parts(&value).join(";"),
            // Family name, given name, middle names, title, what follows.
            ("N", _) => parted = joined(&parts(&value), &[3, 1, 2, 0, 4], " "),
            ("ORG", Some(p)) => p.company = joined(&parts(&value), &[0, 1], ", "),
            ("TEL", Some(p)) => p.phones.push(parts(&value).concat().trim_start_matches("tel:").into()),
            ("EMAIL", Some(p)) => p.mails.push(parts(&value).concat()),
            // Box, more, street, city, region, code, country.
            ("ADR", Some(p)) if p.address.is_empty() => {
                let a = parts(&value);
                let lines = [joined(&a, &[0, 1, 2], " "), joined(&a, &[3, 4, 5], " "), joined(&a, &[6], "")];
                p.address = lines.into_iter().filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
            }
            ("BDAY", Some(p)) => p.birthday = Birthday::parse(&value),
            ("NOTE", Some(p)) => p.note = parts(&value).join(";"),
            _ => {}
        }
    }
    all
}

fn protect(s: &str) -> String {
    s.replace('\\', "\\\\").replace(';', "\\;").replace(',', "\\,").replace('\n', "\\n")
}

pub fn write<'a>(people: impl IntoIterator<Item = &'a Person>) -> String {
    let mut out = String::new();
    let mut add = |name: &str, value: String| {
        // No line is longer than 75 bytes, and a letter is never cut in two.
        let mut room = 75;
        for c in format!("{name}:{value}").chars() {
            if c.len_utf8() > room {
                out.push_str("\r\n ");
                room = 74;
            }
            room -= c.len_utf8();
            out.push(c);
        }
        out.push_str("\r\n");
    };
    for p in people {
        add("BEGIN", "VCARD".into());
        add("VERSION", "3.0".into());
        add("FN", protect(p.title()));
        // The program does not know which part of a name is the family name.
        add("N", format!(";{};;;", protect(p.title())));
        for (name, text) in [("ORG", &p.company), ("NOTE", &p.note)] {
            if !text.is_empty() {
                add(name, protect(text));
            }
        }
        for (name, all) in [("TEL", &p.phones), ("EMAIL", &p.mails)] {
            for one in all {
                add(name, protect(one));
            }
        }
        if !p.address.is_empty() {
            add("ADR", format!(";;{};;;;", protect(&p.address)));
        }
        if let Some(b) = p.birthday {
            add("BDAY", b.text());
        }
        add("END", "VCARD".into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::person::tests::somebody;

    #[test]
    fn what_is_written_can_be_read() {
        let long = Person { note: "ภาษาไทยยาวมาก ".repeat(40).trim().into(), birthday: Birthday::new(None, 2, 29), ..somebody() };
        let text = write([&somebody(), &long]);
        assert!(text.lines().all(|l| l.len() <= 75), "{text}");
        let back = read(&text);
        assert!(back.len() == 2 && back[0].is_same(&somebody()) && back[1].is_same(&long), "{back:?}");
    }

    #[test]
    fn people_without_a_name_stay_so() {
        let number = Person { phones: vec!["191".into()], ..Person::default() };
        let company = Person { company: "Ochre Café".into(), ..number.clone() };
        let back = read(&write([&number, &company]));
        assert!(back.len() == 2 && back[0].is_same(&number) && back[1].is_same(&company), "{back:?}");
    }

    #[test]
    fn old_and_new_versions_are_read() {
        let old = "BEGIN:VCARD\r\nVERSION:2.1\r\nN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:=E0=B8=AA=E0=B8=B8=E0=B8=82;=E0=B8=A1=\r\n=E0=B8=B2;;;\r\nTEL;CELL:0812345678\r\nEND:VCARD\r\n";
        let p = &read(old)[0];
        assert_eq!((p.name.as_str(), p.phones[0].as_str()), ("มา สุข", "0812345678"));
        let new = "\u{feff}BEGIN:vCard\nVERSION:4.0\nFN:Ann\\, B\nitem1.TEL;VALUE=uri;TYPE=\"voice\":tel:+66-2\nADR;TYPE=home:;;1 Road;Town;;10110;Thailand\nBDAY:--0517\nPHOTO:data\nEND:vCard";
        let p = &read(new)[0];
        assert_eq!((p.name.as_str(), p.phones[0].as_str(), p.address.as_str()), ("Ann, B", "+66-2", "1 Road\nTown 10110\nThailand"));
        assert_eq!(p.birthday, Birthday::new(None, 5, 17));
    }

    #[test]
    fn nonsense_is_nobody() {
        for text in [
            "",
            "BEGIN:VCARD",
            "END:VCARD\nFN:x",
            "BEGIN:VCARD\nVERSION:3.0\nEND:VCARD",
            "\u{0}\u{1}:=;:",
            "BEGIN:VCARD\nN;QUOTED-PRINTABLE:=\n=\n=E\nEND:VCARD",
        ] {
            assert!(read(text).iter().all(|p| p.title() == "=E" || p.title().is_empty()), "{text:?}");
        }
        // Many empty names do not become one long line of nothing.
        assert!(read(&"BEGIN:VCARD\nEND:VCARD\n".repeat(1000)).is_empty());
    }
}
