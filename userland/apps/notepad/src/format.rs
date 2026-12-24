//! How a text lies in its file: the letters as bytes, and what ends a line. A file is written as it
//! was read.

/// Letters as bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Encoding {
    #[default]
    Utf8,
    /// UTF-8 with a mark at the start, as some programs of Windows write it.
    Utf8Mark,
    Utf16Le,
    Utf16Be,
    /// Thai with one byte for a letter (TIS-620 and its signs of Windows).
    Thai,
    /// One byte for a letter. It holds any file as it is.
    Latin,
}

/// What ends a line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineEnd {
    #[default]
    Unix,
    Windows,
    Mac,
}

impl Encoding {
    pub const ALL: [(Self, &str); 6] = [
        (Self::Utf8, "UTF-8"),
        (Self::Utf8Mark, "UTF-8 BOM"),
        (Self::Utf16Le, "UTF-16 LE"),
        (Self::Utf16Be, "UTF-16 BE"),
        (Self::Thai, "Windows-874"),
        (Self::Latin, "Latin-1"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|e| e.0 == self).map_or("", |e| e.1)
    }
}

impl LineEnd {
    pub const ALL: [(Self, &str, &str); 3] = [(Self::Unix, "LF", "\n"), (Self::Windows, "CRLF", "\r\n"), (Self::Mac, "CR", "\r")];

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|e| e.0 == self).map_or("", |e| e.1)
    }

    pub fn text(self) -> &'static str {
        Self::ALL.iter().find(|e| e.0 == self).map_or("\n", |e| e.2)
    }
}

/// Signs of Windows-874 that TIS-620 does not have.
const SIGNS: [(u8, char); 9] = [(0x80, '€'), (0x85, '…'), (0x91, '‘'), (0x92, '’'), (0x93, '“'), (0x94, '”'), (0x95, '•'), (0x96, '–'), (0x97, '—')];

fn thai_letter(b: u8) -> Option<char> {
    match b {
        0..0x80 => Some(b.into()),
        0xa0 => Some('\u{a0}'),
        0xa1..=0xda | 0xdf..=0xfb => char::from_u32(0x0e00 + u32::from(b) - 0xa0),
        _ => SIGNS.iter().find(|s| s.0 == b).map(|s| s.1),
    }
}

fn thai_byte(c: char) -> Option<u8> {
    match c {
        '\0'..='\x7f' => Some(c as u8),
        '\u{a0}' => Some(0xa0),
        '\u{0e01}'..='\u{0e3a}' | '\u{0e3f}'..='\u{0e5b}' => u8::try_from(c as u32 - 0x0e00 + 0xa0).ok(),
        _ => SIGNS.iter().find(|s| s.1 == c).map(|s| s.0),
    }
}

/// The text in a file, and how it was written there. Lines end with `\n` in it.
pub fn read(file: &[u8]) -> (String, Encoding, LineEnd) {
    let (text, encoding) = decode(file);
    let windows = text.matches("\r\n").count();
    let (all, returns) = (text.matches('\n').count(), text.matches('\r').count());
    // A file with both keeps what most of its lines have.
    let end = match () {
        () if windows * 2 > all => LineEnd::Windows,
        () if all == 0 && returns > 0 => LineEnd::Mac,
        () => LineEnd::Unix,
    };
    let text = match () {
        () if returns == 0 => text,
        () if end == LineEnd::Mac => text.replace('\r', "\n"),
        () => text.replace("\r\n", "\n"),
    };
    (text, encoding, end)
}

fn decode(file: &[u8]) -> (String, Encoding) {
    if let Some(rest) = file.strip_prefix(b"\xef\xbb\xbf")
        && let Ok(text) = std::str::from_utf8(rest)
    {
        return (text.into(), Encoding::Utf8Mark);
    }
    for (mark, encoding, unit) in
        [(b"\xff\xfe", Encoding::Utf16Le, u16::from_le_bytes as fn([u8; 2]) -> u16), (b"\xfe\xff", Encoding::Utf16Be, u16::from_be_bytes)]
    {
        if let Some(rest) = file.strip_prefix(mark)
            && rest.len() % 2 == 0
            && let Ok(text) = String::from_utf16(&rest.chunks_exact(2).map(|b| unit([b[0], b[1]])).collect::<Vec<_>>())
        {
            return (text, encoding);
        }
    }
    match std::str::from_utf8(file) {
        Ok(text) => (text.into(), Encoding::Utf8),
        Err(_) => match file.iter().map(|b| thai_letter(*b)).collect::<Option<String>>().filter(|_| looks_thai(file)) {
            Some(text) => (text, Encoding::Thai),
            None => (file.iter().map(|b| char::from(*b)).collect(), Encoding::Latin),
        },
    }
}

/// Whether the bytes above ASCII stand in rows, as letters of Thai do. In languages of Europe
/// there are single ones between others.
fn looks_thai(file: &[u8]) -> bool {
    let high = file.iter().filter(|b| **b >= 0xa1).count();
    let rows = file.windows(2).filter(|w| w[0] >= 0xa1 && w[1] >= 0xa1).count();
    !file.contains(&0) && rows * 2 > high
}

/// The bytes for a file, or the first letter that does not exist in this encoding. Lines end with
/// `\n` in the text.
pub fn write(text: &str, encoding: Encoding, end: LineEnd) -> Result<Vec<u8>, char> {
    let changed;
    let text = if end == LineEnd::Unix {
        text
    } else {
        changed = text.replace('\n', end.text());
        &changed
    };
    let single = |byte: fn(char) -> Option<u8>| text.chars().map(|c| byte(c).ok_or(c)).collect();
    let wide = |mark: [u8; 2], bytes: fn(u16) -> [u8; 2]| Ok(mark.into_iter().chain(text.encode_utf16().flat_map(bytes)).collect());
    match encoding {
        Encoding::Utf8 => Ok(text.as_bytes().to_vec()),
        Encoding::Utf8Mark => Ok([b"\xef\xbb\xbf", text.as_bytes()].concat()),
        Encoding::Utf16Le => wide([0xff, 0xfe], u16::to_le_bytes),
        Encoding::Utf16Be => wide([0xfe, 0xff], u16::to_be_bytes),
        Encoding::Thai => single(thai_byte),
        Encoding::Latin => single(|c| u8::try_from(c as u32).ok()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comes_back(file: &[u8]) -> (String, Encoding, LineEnd) {
        let (text, encoding, end) = read(file);
        assert_eq!(write(&text, encoding, end).as_deref(), Ok(file));
        (text, encoding, end)
    }

    #[test]
    fn a_file_comes_back_as_it_was() {
        assert_eq!(comes_back("a\nที่\n".as_bytes()), ("a\nที่\n".into(), Encoding::Utf8, LineEnd::Unix));
        assert_eq!(comes_back(b"\xef\xbb\xbfa\r\nb"), ("a\nb".into(), Encoding::Utf8Mark, LineEnd::Windows));
        assert_eq!(comes_back(b"\xff\xfea\0\x01\x0e"), ("aก".into(), Encoding::Utf16Le, LineEnd::Unix));
        assert_eq!(comes_back(b"\xfe\xff\0a\0\r\0\n\0b"), ("a\nb".into(), Encoding::Utf16Be, LineEnd::Windows));
        assert_eq!(comes_back(b"\xca\xc7\xd1\xca\xb4\xd5\r\nok"), ("สวัสดี\nok".into(), Encoding::Thai, LineEnd::Windows));
        assert_eq!(comes_back(b"caf\xe9 cr\xe8me"), ("café crème".into(), Encoding::Latin, LineEnd::Unix));
        assert_eq!(comes_back(b"a\rb"), ("a\nb".into(), Encoding::Utf8, LineEnd::Mac));
        assert_eq!(comes_back(b""), (String::new(), Encoding::Utf8, LineEnd::Unix));
    }

    #[test]
    fn any_bytes_survive() {
        let all: Vec<u8> = (0..=255).filter(|b| *b != b'\r').collect();
        assert_eq!(comes_back(&all).1, Encoding::Latin);
        // Half a letter after the mark of UTF-16 is no UTF-16.
        assert_eq!(comes_back(b"\xff\xfeabc").1, Encoding::Latin);
        assert_eq!(comes_back(b"\xff\xfe\x00\xd8").1, Encoding::Latin);
    }

    #[test]
    fn it_tells_what_an_encoding_cannot_hold() {
        assert_eq!(write("a漢", Encoding::Thai, LineEnd::Unix), Err('漢'));
        assert_eq!(write("ก", Encoding::Latin, LineEnd::Unix), Err('ก'));
        assert_eq!(write("๛€", Encoding::Thai, LineEnd::Unix).as_deref(), Ok(&b"\xfb\x80"[..]));
    }
}
