//! The ways to write bytes as letters that mail uses: base64, quoted-printable, encoded words in
//! headers, and the names of folders of IMAP. Reading never fails: what is wrong is left out or
//! stays as it is, because others have written it.

const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = u32::from(c[0]) << 16 | u32::from(*c.get(1).unwrap_or(&0)) << 8 | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= c.len() { DIGITS[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

/// Whatever is no digit is skipped, such as the ends of lines.
pub fn from_base64(text: &[u8]) -> Vec<u8> {
    let (mut out, mut n, mut bits) = (Vec::with_capacity(text.len() / 4 * 3), 0u32, 0);
    for b in text {
        let digit = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            // Two texts one after the other: the second one begins anew.
            b'=' => {
                (n, bits) = (0, 0);
                continue;
            }
            _ => continue,
        };
        n = n << 6 | u32::from(digit);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((n >> bits) as u8);
            n &= (1 << bits) - 1;
        }
    }
    out
}

fn hex(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

/// `sign` with two digits behind it stands for a byte.
fn unhex(text: &[u8], sign: u8, mut other: impl FnMut(&[u8], usize, &mut Vec<u8>) -> usize) -> Vec<u8> {
    let (mut out, mut i) = (Vec::with_capacity(text.len()), 0);
    while i < text.len() {
        let pair = (text[i] == sign).then(|| Some(hex(*text.get(i + 1)?)? << 4 | hex(*text.get(i + 2)?)?)).flatten();
        if let Some(b) = pair {
            out.push(b);
            i += 3;
        } else {
            i += other(text, i, &mut out).max(1);
        }
    }
    out
}

pub fn from_quoted(text: &[u8]) -> Vec<u8> {
    unhex(text, b'=', |t, i, out| {
        if t[i] == b'=' {
            // The line goes on, maybe with blanks at its end.
            let blanks = t[i + 1..].iter().take_while(|b| matches!(b, b' ' | b'\t')).count();
            let rest = &t[i + 1 + blanks..];
            if rest.starts_with(b"\r\n") {
                return blanks + 3;
            }
            if rest.starts_with(b"\n") {
                return blanks + 2;
            }
        }
        out.push(t[i]);
        1
    })
}

/// `%41` in the parameters of headers.
pub fn from_percent(text: &[u8]) -> Vec<u8> {
    unhex(text, b'%', |t, i, out| {
        out.push(t[i]);
        1
    })
}

/// Bytes in an encoding by its name. Without one, or with `us-ascii`, bytes that are no UTF-8 are
/// Thai: old programs here send them so.
pub fn decode(bytes: &[u8], charset: Option<&str>) -> String {
    let name = charset.unwrap_or("").trim().to_ascii_lowercase();
    let name = match name.as_str() {
        "" | "us-ascii" | "ascii" | "unknown-8bit" | "x-unknown" => match std::str::from_utf8(bytes) {
            Ok(s) => return s.into(),
            Err(_) => "windows-874",
        },
        "cp874" | "ms874" | "x-windows-874" | "tis620" | "tis620.2533" | "tis-620.2533" => "windows-874",
        n if n.len() <= 40 && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b)) => n,
        _ => "utf-8",
    };
    rt::http::charset::text(bytes, Some(&format!("text/plain; charset={name}")))
}

/// The bytes of one encoded word, and how long it is: `=?charset?B?text?=`.
fn word(s: &[u8]) -> Option<(String, Vec<u8>, usize)> {
    let rest = s.strip_prefix(b"=?")?;
    let end = |from: usize| rest[from..].iter().position(|b| *b == b'?').map(|n| from + n);
    let a = end(0)?;
    let b = end(a + 1)?;
    let c = end(b + 1)?;
    if rest.get(c + 1) != Some(&b'=') || a > 60 {
        return None;
    }
    let text = &rest[b + 1..c];
    let bytes = match &rest[a + 1..b] {
        b"B" | b"b" => from_base64(text),
        b"Q" | b"q" => from_quoted(&text.iter().map(|b| if *b == b'_' { b' ' } else { *b }).collect::<Vec<_>>()),
        _ => return None,
    };
    // `utf-8*th` also tells the language.
    let charset = std::str::from_utf8(&rest[..a]).ok()?.split('*').next()?.to_ascii_lowercase();
    Some((charset, bytes, c + 4))
}

/// The text of a header with its encoded words.
pub fn words(raw: &[u8]) -> String {
    let (mut out, mut plain) = (String::new(), Vec::new());
    // Words after each other are joined first: some programs cut a letter in the middle.
    let mut open: Option<(String, Vec<u8>)> = None;
    let mut i = 0;
    while i < raw.len() {
        let Some((charset, bytes, len)) = word(&raw[i..]) else {
            plain.push(raw[i]);
            i += 1;
            continue;
        };
        i += len;
        // Blanks between two words do not count.
        let is_next = open.is_some() && plain.iter().all(u8::is_ascii_whitespace);
        match &mut open {
            Some((c, all)) if is_next && *c == charset => all.extend(bytes),
            _ => {
                if let Some((c, all)) = open.take() {
                    out += &decode(&all, Some(&c));
                }
                if !is_next {
                    out += &decode(&plain, None);
                }
                open = Some((charset, bytes));
            }
        }
        plain.clear();
    }
    if let Some((c, all)) = open {
        out += &decode(&all, Some(&c));
    }
    clean(&(out + &decode(&plain, None)))
}

/// One line without signs that nobody sees, or that turn the order of the letters around to make a
/// name look like another one.
pub fn clean(s: &str) -> String {
    s.chars().filter_map(|c| if c.is_whitespace() { Some(' ') } else { Some(c).filter(|c| is_shown(*c)) }).collect::<String>().trim().into()
}

pub fn is_shown(c: char) -> bool {
    !(c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}' | '\u{feff}' | '\u{ad}'))
}

/// A text for a header: as it is if it can be, else in encoded words, on lines that are short enough.
pub fn to_words(s: &str) -> String {
    let s = clean(s);
    if s.is_ascii() && !s.contains("=?") && s.len() <= 900 {
        return s;
    }
    let (mut out, mut part) = (Vec::new(), String::new());
    for c in s.chars() {
        if part.len() + c.len_utf8() > 42 {
            out.push(std::mem::take(&mut part));
        }
        part.push(c);
    }
    out.push(part);
    out.iter().map(|p| format!("=?UTF-8?B?{}?=", base64(p.as_bytes()))).collect::<Vec<_>>().join("\r\n ")
}

/// The name of a folder as IMAP sends it (RFC 3501, 5.1.3).
pub fn from_folder(s: &str) -> String {
    let (mut out, mut rest) = (String::new(), s);
    while let Some((before, after)) = rest.split_once('&') {
        out += before;
        let Some((coded, next)) = after.split_once('-') else {
            rest = &rest[before.len()..];
            return out + rest;
        };
        if coded.is_empty() {
            out.push('&');
        } else {
            let bytes = from_base64(coded.replace(',', "/").as_bytes());
            let units = bytes.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c));
            out.extend(char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)));
        }
        rest = next;
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_both_ways() {
        for (plain, coded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg==")] {
            assert_eq!(base64(plain.as_bytes()), coded);
            assert_eq!(from_base64(coded.as_bytes()), plain.as_bytes());
        }
        assert_eq!(from_base64(b"Zm\r\n9v!!YmFy"), b"foobar");
        assert_eq!(from_base64(b"Zg==Zg=="), b"ff");
    }

    #[test]
    fn quoted_printable() {
        assert_eq!(from_quoted(b"a=3Db=\r\nc=  \nd = e=4"), b"a=bcd = e=4");
        assert_eq!(decode(&from_quoted(b"=E0=B8=81"), Some("UTF-8")), "ก");
        assert_eq!(from_quoted(b"="), b"=");
        assert_eq!(from_quoted("=กข".as_bytes()), "=กข".as_bytes());
    }

    #[test]
    fn thai_in_all_encodings() {
        // สวัสดี
        let old = [0xca, 0xc7, 0xd1, 0xca, 0xb4, 0xd5];
        for name in ["TIS-620", "windows-874", "iso-8859-11", "cp874", "us-ascii"] {
            assert_eq!(decode(&old, Some(name)), "สวัสดี", "{name}");
        }
        assert_eq!(decode(&old, None), "สวัสดี");
        assert_eq!(decode("สวัสดี".as_bytes(), None), "สวัสดี");
        assert_eq!(decode("สวัสดี".as_bytes(), Some("\"; charset=evil")), "สวัสดี");
        assert_eq!(words(b"=?TIS-620?B?ysfRyrTV?="), "สวัสดี");
        assert_eq!(words(b"=?windows-874?Q?=CA=C7=D1=CA=B4=D5_A?= B"), "สวัสดี A B");
    }

    #[test]
    fn encoded_words() {
        assert_eq!(words(b"Re: =?UTF-8?B?4LiB?= =?UTF-8?B?4LiC?= x"), "Re: กข x");
        // A letter that was cut between two words.
        assert_eq!(words(b"=?UTF-8?B?4Lg=?=\r\n =?UTF-8?B?gQ==?="), "ก");
        assert_eq!(words(b"a =? b ?= =?x?y?z?= =?UTF-8?B?"), "a =? b ?= =?x?y?z?= =?UTF-8?B?");
        assert_eq!(words("ตรงๆ".as_bytes()), "ตรงๆ");
        assert_eq!(words("exe\u{202e}gpj.x\u{7}".as_bytes()), "exegpj.x");
        for s in ["Hello", "สวัสดีครับ วันนี้อากาศดีมาก เลยอยากชวนไปเดินเล่นที่สวนด้วยกัน", "=?fake?=", ""]
        {
            let coded = to_words(s);
            assert_eq!(words(coded.as_bytes()), s);
            assert!(coded.lines().all(|l| l.len() <= 76), "{coded}");
        }
        assert_eq!(to_words("a\r\nBcc: x"), "a  Bcc: x");
    }

    #[test]
    fn folders() {
        assert_eq!(from_folder("INBOX"), "INBOX");
        assert_eq!(from_folder("A&-B"), "A&B");
        assert_eq!(from_folder("&DgIOMg4n-/x"), "ขาว/x");
        assert_eq!(from_folder("a&broken"), "a&broken");
        assert_eq!(from_folder("&2D0-"), "\u{fffd}");
    }
}
