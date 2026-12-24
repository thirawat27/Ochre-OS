//! Ways to write bytes and texts as other texts, and back.

/// Why something cannot be read, in English for `tr`, and at which letter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wrong {
    pub what: &'static str,
    /// Counted from 1, or 0 when it is about the whole.
    pub at: usize,
}

type Bytes = Result<Vec<u8>, Wrong>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    Base64,
    Hex,
    Url,
    Html,
}

const SIGNS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// The names of letters that HTML pages use most.
const NAMES: [(&str, char); 24] = [
    ("amp", '&'),
    ("lt", '<'),
    ("gt", '>'),
    ("quot", '"'),
    ("apos", '\''),
    ("nbsp", '\u{a0}'),
    ("copy", '©'),
    ("reg", '®'),
    ("trade", '™'),
    ("hellip", '…'),
    ("mdash", '—'),
    ("ndash", '–'),
    ("lsquo", '‘'),
    ("rsquo", '’'),
    ("ldquo", '“'),
    ("rdquo", '”'),
    ("laquo", '«'),
    ("raquo", '»'),
    ("bull", '•'),
    ("middot", '·'),
    ("deg", '°'),
    ("times", '×'),
    ("euro", '€'),
    ("pound", '£'),
];

impl Code {
    pub fn write(self, bytes: &[u8]) -> String {
        match self {
            Self::Base64 => base64(bytes),
            Self::Hex => hex(bytes),
            Self::Url => {
                bytes.iter().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(b) { char::from(*b).to_string() } else { format!("%{b:02X}") }).collect()
            }
            Self::Html => {
                let mut out = String::with_capacity(bytes.len());
                for c in String::from_utf8_lossy(bytes).chars() {
                    match c {
                        '&' => out.push_str("&amp;"),
                        '<' => out.push_str("&lt;"),
                        '>' => out.push_str("&gt;"),
                        '"' => out.push_str("&quot;"),
                        '\'' => out.push_str("&#39;"),
                        c => out.push(c),
                    }
                }
                out
            }
        }
    }

    pub fn read(self, text: &str) -> Bytes {
        match self {
            Self::Base64 => from_base64(text),
            Self::Hex => from_hex(text),
            Self::Url => from_url(text),
            Self::Html => Ok(from_html(text).into_bytes()),
        }
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().flat_map(|b| [b >> 4, b & 15]).filter_map(|d| char::from_digit(d.into(), 16)).collect()
}

fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for three in bytes.chunks(3) {
        let v = three.iter().fold(0u32, |v, b| v << 8 | u32::from(*b)) << (8 * (3 - three.len()));
        for i in 0..4 {
            out.push(if i <= three.len() { SIGNS[(v >> (18 - 6 * i) & 63) as usize].into() } else { '=' });
        }
    }
    out
}

/// Also takes the signs for addresses (`-` and `_`), line breaks, and a missing `=`.
fn from_base64(text: &str) -> Bytes {
    let (mut out, mut bits, mut n, mut ended) = (Vec::new(), 0u32, 0, false);
    for (i, c) in text.chars().enumerate().filter(|(_, c)| !c.is_whitespace()) {
        let c = match c {
            '-' => '+',
            '_' => '/',
            c => c,
        };
        if c == '=' {
            ended = true;
            continue;
        }
        let sign = SIGNS.iter().position(|s| char::from(*s) == c).filter(|_| !ended);
        let Some(sign) = sign else { return Err(Wrong { what: "This letter is not used in Base64", at: i + 1 }) };
        bits = bits << 6 | sign as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    if n == 6 { Err(Wrong { what: "The end is missing", at: 0 }) } else { Ok(out) }
}

/// Takes digits with or without spaces, commas, colons and `0x` between them.
fn from_hex(text: &str) -> Bytes {
    let (mut out, mut half) = (Vec::new(), None);
    let mut letters = text.chars().enumerate().peekable();
    while let Some((i, c)) = letters.next() {
        if c.is_whitespace() || matches!(c, ',' | ':' | '-') {
            continue;
        }
        if c == '0' && half.is_none() && letters.next_if(|(_, x)| matches!(x, 'x' | 'X')).is_some() {
            continue;
        }
        let Some(d) = c.to_digit(16) else { return Err(Wrong { what: "This is no hexadecimal digit", at: i + 1 }) };
        half = match half {
            None => Some(d as u8),
            Some(h) => {
                out.push(h << 4 | d as u8);
                None
            }
        };
    }
    if half.is_some() { Err(Wrong { what: "Two digits make a byte, and one is missing", at: 0 }) } else { Ok(out) }
}

fn from_url(text: &str) -> Bytes {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c != '%' {
            out.extend_from_slice(&rest.as_bytes()[..c.len_utf8()]);
            rest = &rest[c.len_utf8()..];
            continue;
        }
        let byte = rest.get(1..3).filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit())).and_then(|h| u8::from_str_radix(h, 16).ok());
        let Some(byte) = byte else {
            let at = text[..text.len() - rest.len()].chars().count() + 1;
            return Err(Wrong { what: "Two hexadecimal digits have to follow the %", at });
        };
        out.push(byte);
        rest = &rest[3..];
    }
    Ok(out)
}

/// What is no name of a letter stays as it is, as in a browser.
fn from_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // The longest number is as long as `#x10ffff`.
        let end = rest.bytes().take(12).position(|b| b == b';');
        let letter = end.and_then(|end| {
            let name = &rest[1..end];
            match name.strip_prefix('#') {
                Some(n) => {
                    let n = n.strip_prefix(['x', 'X']).map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok());
                    n.and_then(char::from_u32).filter(|c| *c != '\0')
                }
                None => NAMES.iter().find(|n| n.0 == name).map(|n| n.1),
            }
        });
        match (letter, end) {
            (Some(c), Some(end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_goes_both_ways() {
        // RFC 4648.
        for (plain, coded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
            assert_eq!(Code::Base64.write(plain.as_bytes()), coded);
            assert_eq!(Code::Base64.read(coded).unwrap(), plain.as_bytes());
        }
        assert_eq!(Code::Base64.read("-_8\n").unwrap(), [0xfb, 0xff]);
        assert_eq!(Code::Base64.read("Zg=="), Code::Base64.read(" Z g"));
        assert_eq!(Code::Base64.read("Zm9*").unwrap_err().at, 4);
        assert_eq!(Code::Base64.read("Zg==Zg").unwrap_err().at, 5);
        assert_eq!(Code::Base64.read("Z").unwrap_err().at, 0);
    }

    #[test]
    fn hexadecimal_digits_may_stand_apart() {
        assert_eq!(Code::Hex.write("กA".as_bytes()), "e0b88141");
        for t in ["e0b88141", "E0 B8 81 41", "e0:b8:81:41", "0xe0, 0xb8, 0x81, 0x41\n"] {
            assert_eq!(Code::Hex.read(t).unwrap(), "กA".as_bytes(), "{t}");
        }
        assert_eq!(Code::Hex.read("0g").unwrap_err().at, 2);
        assert_eq!(Code::Hex.read("abc").unwrap_err().at, 0);
        assert_eq!(Code::Hex.read("00").unwrap(), [0]);
    }

    #[test]
    fn addresses_keep_their_letters() {
        assert_eq!(Code::Url.write("a b&ก~".as_bytes()), "a%20b%26%E0%B8%81~");
        assert_eq!(Code::Url.read("a%20b%26%e0%B8%81+ก").unwrap(), "a b&ก+ก".as_bytes());
        for (t, at) in [("ก%", 2), ("%4", 1), ("a%+1", 2), ("%กก", 1)] {
            assert_eq!(Code::Url.read(t).unwrap_err().at, at, "{t}");
        }
    }

    #[test]
    fn html_reads_what_it_knows() {
        let t = "<a href=\"x\">'&'</a>";
        assert_eq!(Code::Html.read(&Code::Html.write(t.as_bytes())).unwrap(), t.as_bytes());
        let read = |t: &str| String::from_utf8(Code::Html.read(t).unwrap()).unwrap();
        assert_eq!(read("&copy; &#3585;&#x0E02; &what; & &#0; &#xffffffffff; &amp;lt;"), "© กข &what; & &#0; &#xffffffffff; &lt;");
        assert_eq!(read("&กกกกกกกก;&"), "&กกกกกกกก;&");
    }
}
