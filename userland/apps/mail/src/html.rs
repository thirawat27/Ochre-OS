//! Turns a message in HTML into text. Nothing in it runs and nothing is loaded: scripts, styles and
//! forms go, a picture is its description, and a link says where it really leads.

use crate::code::is_shown;

/// Much more than anybody reads.
const MOST: usize = 2 << 20;

struct Tag<'a> {
    name: String,
    closes: bool,
    inside: &'a str,
}

/// Reads the tag at the start of `s`, which begins with `<`. How long it is, too.
fn tag(s: &str) -> Option<(Tag<'_>, usize)> {
    let b = s.as_bytes();
    let closes = b.get(1) == Some(&b'/');
    let from = 1 + usize::from(closes);
    let to = from + b.get(from..)?.iter().take_while(|c| c.is_ascii_alphanumeric()).count();
    if to == from {
        return None;
    }
    let mut quote = None;
    for (i, c) in b.iter().enumerate().skip(to) {
        match (quote, c) {
            (None, b'>') => return Some((Tag { name: s[from..to].to_ascii_lowercase(), closes, inside: &s[to..i] }, i + 1)),
            (None, b'"' | b'\'') if b[i - 1] == b'=' => quote = Some(*c),
            (Some(q), c) if q == *c => quote = None,
            _ => {}
        }
    }
    None
}

impl Tag<'_> {
    fn value(&self, name: &str) -> Option<String> {
        let b = self.inside.as_bytes();
        let mut i = 0;
        while i < b.len() {
            while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
                i += 1;
            }
            let from = i;
            while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'=' {
                i += 1;
            }
            let key = &self.inside[from..i];
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if b.get(i) != Some(&b'=') {
                continue;
            }
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            let quote = b.get(i).copied().filter(|q| matches!(q, b'"' | b'\''));
            i += usize::from(quote.is_some());
            let start = i;
            while i < b.len() && quote.map_or(!b[i].is_ascii_whitespace(), |q| b[i] != q) {
                i += 1;
            }
            if key.eq_ignore_ascii_case(name) {
                return Some(entities(&self.inside[start..i]));
            }
            i += 1;
        }
        None
    }

    /// The sender does not want this to be seen, such as the text for the list of messages.
    fn is_hidden(&self) -> bool {
        const EMPTY: [&str; 9] = ["br", "img", "hr", "input", "meta", "link", "col", "wbr", "area"];
        let style = || self.value("style").unwrap_or_default().replace(' ', "").to_ascii_lowercase();
        !self.closes && !EMPTY.contains(&self.name.as_str()) && (style().contains("display:none") || style().contains("visibility:hidden"))
    }
}

fn entity(name: &str) -> Option<char> {
    if let Some(n) = name.strip_prefix('#') {
        let n = n.strip_prefix(['x', 'X']).map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok())?;
        return char::from_u32(n).filter(|c| *c != '\0');
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "hellip" => '…',
        "ndash" => '–',
        "mdash" => '—',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "laquo" => '«',
        "raquo" => '»',
        "bull" => '•',
        "middot" => '·',
        "times" => '×',
        "deg" => '°',
        "euro" => '€',
        "pound" => '£',
        "yen" => '¥',
        "cent" => '¢',
        "sect" => '§',
        "larr" => '←',
        "rarr" => '→',
        "zwnj" | "zwj" | "shy" => '\u{ad}',
        _ => return None,
    })
}

fn entities(s: &str) -> String {
    let (mut out, mut rest) = (String::with_capacity(s.len()), s);
    while let Some(i) = rest.find('&') {
        out += &rest[..i];
        rest = &rest[i..];
        let end = rest.bytes().take(12).position(|b| b == b';');
        match end.and_then(|e| Some((entity(&rest[1..e])?, e))) {
            Some((c, e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

/// The text as it is put together.
#[derive(Default)]
struct Out {
    text: String,
    /// A blank stands before the next word.
    blank: bool,
}

impl Out {
    /// Ends the line, and leaves at most so many empty ones.
    fn line(&mut self, empty: usize) {
        self.blank = false;
        if self.text.is_empty() {
            return;
        }
        // No further back than it matters: a message can have a million empty lines.
        let have = self.text.bytes().rev().take(empty + 1).take_while(|b| *b == b'\n').count();
        (have..=empty).for_each(|_| self.text.push('\n'));
    }

    fn put(&mut self, s: &str, kept: bool) {
        for c in s.chars() {
            if kept && c == '\n' {
                self.text.push('\n');
            } else if kept && c == ' ' {
                self.text.push(' ');
            } else if c.is_whitespace() {
                self.blank = true;
            } else if is_shown(c) {
                if std::mem::take(&mut self.blank) && !self.text.is_empty() && !self.text.ends_with('\n') {
                    self.text.push(' ');
                }
                self.text.push(c);
            }
        }
    }
}

pub fn to_text(html: &str) -> String {
    let mut rest = html;
    let mut out = Out::default();
    // The addresses of the open links, and where their words begin.
    let mut links: Vec<(String, usize)> = Vec::new();
    let mut kept = 0usize;
    while !rest.is_empty() && out.text.len() < MOST {
        let at = rest.find('<').unwrap_or(rest.len());
        out.put(&entities(&rest[..at]), kept > 0);
        rest = &rest[at..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.find("-->").map_or("", |e| &comment[e + 3..]);
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            rest = rest.find('>').map_or("", |e| &rest[e + 1..]);
            continue;
        }
        let Some((t, len)) = tag(rest) else {
            // A tag that never ends: neither does any other one behind it, so all of it is text.
            if rest.as_bytes().get(1).is_some_and(|b| b.is_ascii_alphabetic() || *b == b'/') {
                out.put(rest, false);
                break;
            }
            // A lonely sign.
            if !rest.is_empty() {
                out.put("<", false);
                rest = &rest[1..];
            }
            continue;
        };
        rest = &rest[len..];
        let skipped =
            matches!(t.name.as_str(), "script" | "style" | "head" | "title" | "noscript" | "template" | "svg" | "select" | "textarea" | "object" | "iframe");
        if !t.closes && (skipped || t.is_hidden()) {
            rest = behind(rest, &t.name);
            continue;
        }
        match t.name.as_str() {
            "br" => {
                out.blank = false;
                if !out.text.is_empty() && !out.text.ends_with("\n\n") {
                    out.text.push('\n');
                }
            }
            "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" | "ul" | "ol" | "table" | "hr" => out.line(1),
            "div" | "tr" | "section" | "article" | "header" | "footer" | "center" | "dt" | "dd" | "address" => out.line(0),
            "li" => {
                out.line(0);
                if !t.closes {
                    out.put("• ", true);
                }
            }
            "td" | "th" => out.blank = true,
            "pre" => {
                out.line(0);
                kept = if t.closes { kept.saturating_sub(1) } else { kept + 1 };
            }
            "img" => {
                if let Some(alt) = t.value("alt").filter(|a| !a.trim().is_empty()) {
                    out.put(&format!("[{}]", alt.trim()), false);
                }
            }
            "a" if t.closes => {
                if let Some((address, from)) = links.pop() {
                    let words = out.text.get(from..).unwrap_or("").trim();
                    let is_known = words.is_empty() && address.is_empty()
                        || words.trim_end_matches('/') == address.trim_end_matches('/')
                        || address.strip_prefix("mailto:") == Some(words);
                    if !is_known && !address.is_empty() {
                        out.put(&format!(" <{address}>"), false);
                    }
                }
            }
            "a" if links.len() < 64 => {
                let address = t.value("href").unwrap_or_default();
                let address: String = address.trim().chars().filter(|c| is_shown(*c) && !c.is_whitespace()).take(2000).collect();
                let is_plain = ["http://", "https://", "mailto:"].iter().any(|s| address.get(..s.len()).is_some_and(|a| a.eq_ignore_ascii_case(s)));
                links.push((if is_plain { address } else { String::new() }, out.text.len()));
            }
            _ => {}
        }
    }
    out.text.trim().to_owned()
}

/// What comes after the end of the element `name`, which has just begun.
fn behind<'a>(mut rest: &'a str, name: &str) -> &'a str {
    // Inside of a script a `<` is no tag, and quotes are not to be paired.
    if matches!(name, "script" | "style" | "title" | "textarea") {
        while let Some(i) = rest.find("</") {
            rest = &rest[i + 2..];
            if rest.get(..name.len()).is_some_and(|n| n.eq_ignore_ascii_case(name)) {
                return rest.find('>').map_or("", |e| &rest[e + 1..]);
            }
        }
        return "";
    }
    let mut open = 1;
    while let Some(i) = rest.find('<') {
        rest = &rest[i..];
        match tag(rest) {
            Some((t, len)) if t.name == name => {
                rest = &rest[len..];
                open = if t.closes { open - 1 } else { open + 1 };
                if open == 0 {
                    return rest;
                }
            }
            Some((_, len)) => rest = &rest[len..],
            None if rest.as_bytes().get(1).is_some_and(|b| b.is_ascii_alphabetic() || *b == b'/') => return "",
            None => rest = &rest[1..],
        }
    }
    ""
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page() {
        let html = "<html><head><title>x</title><style>p{a:b}</style></head><body><h1>สวัสดี</h1>\n<p>One  two<br>three &amp; four&nbsp;&#3585;</p><ul><li>a<li>b</ul><script>if (a<b) alert('<p>')</script><p>end</body>";
        assert_eq!(to_text(html), "สวัสดี\n\nOne two\nthree & four ก\n\n• a\n• b\n\nend");
    }

    #[test]
    fn links_tell_where_they_lead() {
        assert_eq!(to_text("<a href='https://evil.example/x'>https://bank.example</a>"), "https://bank.example <https://evil.example/x>");
        assert_eq!(to_text("<a href=\"https://a.example/\">https://a.example</a> <a href=mailto:a@b.c>a@b.c</a>"), "https://a.example a@b.c");
        assert_eq!(to_text("<a href='javascript:alert(1)'>click</a>"), "click");
    }

    #[test]
    fn no_pictures_and_nothing_hidden() {
        assert_eq!(to_text("<img src='https://spy.example/1.gif'><img src=x alt='A cat'>"), "[A cat]");
        assert_eq!(to_text("<div style='display: none'>secret<div>more</div></div><p>seen"), "seen");
    }

    #[test]
    fn hostile() {
        assert_eq!(to_text("a < b <"), "a < b <");
        assert_eq!(to_text("<"), "<");
        assert_eq!(to_text("<!-- never ends"), "");
        assert_eq!(to_text("<p title=\"never ends"), "<p title=\"never ends");
        assert_eq!(to_text("<script>never ends"), "");
        assert_eq!(to_text("&#x110000; &#0; &nothing; &"), "&#x110000; &#0; &nothing; &");
        for part in ["<div>", "<a href=http://x>", "<b", "&", "</p>", "<pre>\n", "<script>", "<div style=display:none>", "<ก"] {
            // So many that anything but one pass through them takes too long.
            to_text(&part.repeat(200_000));
        }
    }
}
