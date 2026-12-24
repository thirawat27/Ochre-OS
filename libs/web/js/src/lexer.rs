//! Tokens of ECMAScript source, read on demand: the parser says whether a
//! `/` may start a regular expression and when a template goes on.

use alloc::string::String;

use crate::value::{JsStr, StrBuf};

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Num(f64),
    /// Digits (with a radix prefix) of a BigInt literal.
    BigInt(String),
    Str(JsStr),
    /// A piece of a template: cooked (none for a bad escape) and raw text;
    /// `true` at the closing backquote.
    Template(Option<JsStr>, JsStr, bool),
    /// A name that is not reserved; `true` if written with escapes.
    Ident(JsStr, bool),
    Private(JsStr),
    /// `%name` in the interpreter's own library.
    Intrinsic(String),
    Kw(&'static str),
    Punct(&'static str),
    Regex(JsStr, JsStr),
    Eof,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub tok: Tok,
    /// A line break comes before this token.
    pub nl: bool,
    /// Byte offsets in the source.
    pub pos: usize,
    pub end: usize,
}

const KEYWORDS: &[&str] = &[
    "var",
    "const",
    "function",
    "return",
    "if",
    "else",
    "for",
    "while",
    "do",
    "break",
    "continue",
    "new",
    "delete",
    "typeof",
    "instanceof",
    "in",
    "this",
    "null",
    "true",
    "false",
    "throw",
    "try",
    "catch",
    "finally",
    "switch",
    "case",
    "default",
    "void",
    "class",
    "extends",
    "super",
    "with",
    "debugger",
    "import",
    "export",
    "enum",
];

/// Longest first for each first character.
const PUNCTS: &[&str] = &[
    ">>>=", "...", "===", "!==", "**=", "<<=", ">>=", ">>>", "&&=", "||=", "??=", "=>", "==", "!=", "<=", ">=", "&&", "||", "??", "?.", "++", "--", "+=", "-=",
    "*=", "/=", "%=", "&=", "|=", "^=", "**", "<<", ">>", "{", "}", "(", ")", "[", "]", ";", ",", "<", ">", "+", "-", "*", "/", "%", "&", "|", "^", "!", "~",
    "?", ":", "=", ".", "@",
];

type R<T> = Result<T, String>;

#[derive(Clone)]
pub struct Lexer<'a> {
    pub src: &'a str,
    pub i: usize,
    /// Accepts `%name`.
    pub library: bool,
    /// HTML-like comments are only for scripts.
    pub module: bool,
}

impl<'a> Lexer<'a> {
    fn byte(&self, k: usize) -> u8 {
        self.src.as_bytes().get(self.i + k).copied().unwrap_or(0)
    }
    fn rest(&self) -> &'a str {
        &self.src[self.i..]
    }
    fn char(&self) -> char {
        self.rest().chars().next().unwrap_or('\0')
    }

    /// Skip white space and comments; whether a line break was among them.
    fn space(&mut self) -> R<bool> {
        let mut nl = self.i == 0;
        loop {
            match self.byte(0) {
                b' ' | b'\t' | 0x0b | 0x0c => self.i += 1,
                b'\n' | b'\r' => {
                    nl = true;
                    self.i += 1;
                }
                b'/' if self.byte(1) == b'/' => self.line(),
                b'/' if self.byte(1) == b'*' => {
                    let end = self.src[self.i + 2..].find("*/").ok_or("unterminated comment")?;
                    let c = &self.src[self.i + 2..self.i + 2 + end];
                    nl |= c.contains(['\n', '\r', '\u{2028}', '\u{2029}']);
                    self.i += end + 4;
                }
                b'#' if self.i == 0 && self.byte(1) == b'!' => self.line(),
                // Old pages wrap scripts in HTML comments.
                b'<' if !self.module && self.rest().starts_with("<!--") => self.line(),
                b'-' if !self.module && nl && self.rest().starts_with("-->") => self.line(),
                c if c >= 0x80 => {
                    let c = self.char();
                    if matches!(c, '\u{2028}' | '\u{2029}') {
                        nl = true;
                    } else if !c.is_whitespace() && c != '\u{feff}' {
                        return Ok(nl);
                    }
                    self.i += c.len_utf8();
                }
                _ => return Ok(nl),
            }
        }
    }
    fn line(&mut self) {
        self.i += self.rest().find(['\n', '\r', '\u{2028}', '\u{2029}']).unwrap_or(self.rest().len());
    }

    pub fn next(&mut self, regex: bool) -> R<Token> {
        let nl = self.space()?;
        let pos = self.i;
        let c = self.byte(0);
        let tok = match c {
            _ if self.i >= self.src.len() => Tok::Eof,
            b'0'..=b'9' => self.number()?,
            b'.' if self.byte(1).is_ascii_digit() => self.number()?,
            b'"' | b'\'' => self.string()?,
            b'`' => {
                self.i += 1;
                self.template()?
            }
            b'/' if regex => self.regex()?,
            b'#' => {
                self.i += 1;
                Tok::Private(self.ident()?.0)
            }
            b'%' if self.library && self.byte(1).is_ascii_alphabetic() => {
                self.i += 1;
                Tok::Intrinsic(String::from(self.ident()?.0.as_str()))
            }
            b'\\' => {
                let (s, esc) = self.ident()?;
                Tok::Ident(s, esc)
            }
            _ if is_id_start(self.char()) => {
                let (s, esc) = self.ident()?;
                match KEYWORDS.iter().find(|k| ***k == *s) {
                    Some(_) if esc => return Err(String::from("keyword must not contain escapes")),
                    Some(k) => Tok::Kw(k),
                    None => Tok::Ident(s, esc),
                }
            }
            // `a?.5:b` is a condition.
            b'?' if self.byte(1) == b'.' && self.byte(2).is_ascii_digit() => {
                self.i += 1;
                Tok::Punct("?")
            }
            _ => {
                let p = PUNCTS.iter().find(|p| self.rest().starts_with(**p)).ok_or_else(|| alloc::format!("unexpected character {:?}", self.char()))?;
                self.i += p.len();
                Tok::Punct(p)
            }
        };
        Ok(Token { tok, nl, pos, end: self.i })
    }

    fn ident(&mut self) -> R<(JsStr, bool)> {
        let start = self.i;
        // Almost every name is plain ASCII.
        while matches!(self.byte(0), b'a'..=b'z' | b'A'..=b'Z' | b'_' | b'$' | b'0'..=b'9') {
            self.i += 1;
        }
        if self.byte(0) < 0x80 && self.byte(0) != b'\\' {
            if start == self.i {
                return Err(String::from("name expected"));
            }
            return Ok((JsStr::from(&self.src[start..self.i]), false));
        }
        let mut out = String::from(&self.src[start..self.i]);
        let mut esc = false;
        while self.i < self.src.len() {
            let c = if self.byte(0) == b'\\' {
                if self.byte(1) != b'u' {
                    return Err(String::from("bad escape in name"));
                }
                self.i += 2;
                esc = true;
                let c = self.unicode().and_then(char::from_u32).ok_or("bad escape in name")?;
                if !is_id_part(c) {
                    return Err(String::from("bad escape in name"));
                }
                c
            } else {
                let c = self.char();
                if !(if out.is_empty() { is_id_start(c) } else { is_id_part(c) }) {
                    break;
                }
                self.i += c.len_utf8();
                c
            };
            out.push(c);
        }
        if out.is_empty() {
            return Err(String::from("name expected"));
        }
        Ok((JsStr::from_string(out), esc))
    }

    fn hex(&mut self, n: usize) -> Option<u32> {
        let h = self.src.get(self.i..self.i + n).filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))?;
        self.i += n;
        u32::from_str_radix(h, 16).ok()
    }
    /// After `\u`: `XXXX` or `{X...}`.
    fn unicode(&mut self) -> Option<u32> {
        if self.byte(0) != b'{' {
            return self.hex(4);
        }
        let end = self.rest().find('}')?;
        let h = &self.rest()[1..end];
        if h.is_empty() || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let v = u32::from_str_radix(h.trim_start_matches('0'), 16).or_else(|_| if h.bytes().all(|b| b == b'0') { Ok(0) } else { Err(()) }).ok()?;
        self.i += end + 1;
        (v <= 0x10ffff).then_some(v)
    }

    fn number(&mut self) -> R<Tok> {
        let radix = match (self.byte(0), self.byte(1) | 0x20) {
            (b'0', b'x') => 16,
            (b'0', b'o') => 8,
            (b'0', b'b') => 2,
            _ => 10,
        };
        let start = self.i;
        let tok = if radix != 10 {
            self.i += 2;
            let mut v = 0f64;
            let mut text = String::from(&self.src[start..start + 2]);
            while let Some(d) = (self.byte(0) as char).to_digit(radix).or((self.byte(0) == b'_').then_some(99)) {
                if d != 99 {
                    v = v * radix as f64 + d as f64;
                    text.push(self.byte(0) as char);
                }
                self.i += 1;
            }
            if text.len() == 2 {
                return Err(String::from("bad number"));
            }
            if self.byte(0) == b'n' {
                self.i += 1;
                Tok::BigInt(text)
            } else {
                Tok::Num(v)
            }
        } else {
            let mut text = String::new();
            self.digits(&mut text);
            if self.byte(0) == b'n' {
                self.i += 1;
                Tok::BigInt(text)
            } else if text.len() > 1 && text.starts_with('0') && text.bytes().all(|b| (b'0'..b'8').contains(&b)) && self.byte(0) != b'.' {
                // Old octal numbers.
                Tok::Num(text.bytes().fold(0.0, |v, b| v * 8.0 + (b - b'0') as f64))
            } else {
                if self.byte(0) == b'.' {
                    text.push('.');
                    self.i += 1;
                    self.digits(&mut text);
                }
                if self.byte(0) | 0x20 == b'e' {
                    let sign = matches!(self.byte(1), b'+' | b'-');
                    if self.byte(1 + sign as usize).is_ascii_digit() {
                        text.push('e');
                        if sign {
                            text.push(self.byte(1) as char);
                        }
                        self.i += 1 + sign as usize;
                        self.digits(&mut text);
                    }
                }
                Tok::Num(alloc::format!("0{text}").parse().map_err(|_| "bad number")?)
            }
        };
        if is_id_part(self.char()) && self.i < self.src.len() {
            return Err(String::from("identifier directly after number"));
        }
        Ok(tok)
    }
    fn digits(&mut self, out: &mut String) {
        while self.byte(0).is_ascii_digit() || self.byte(0) == b'_' {
            if self.byte(0) != b'_' {
                out.push(self.byte(0) as char);
            }
            self.i += 1;
        }
    }

    /// An escape, after the backslash.
    fn escape(&mut self, out: &mut StrBuf, template: bool) -> R<()> {
        if self.i >= self.src.len() {
            return Err(String::from("unterminated string"));
        }
        let c = self.char();
        self.i += c.len_utf8();
        match c {
            'n' => out.push_unit(10),
            't' => out.push_unit(9),
            'r' => out.push_unit(13),
            'b' => out.push_unit(8),
            'f' => out.push_unit(12),
            'v' => out.push_unit(11),
            '0'..='7' if !template => {
                let mut v = c as u32 - 48;
                for _ in 0..2 {
                    let d = self.byte(0);
                    if !(b'0'..b'8').contains(&d) || v * 8 + (d - 48) as u32 > 255 {
                        break;
                    }
                    v = v * 8 + (d - 48) as u32;
                    self.i += 1;
                }
                out.push_code(v);
            }
            '0' if !self.byte(0).is_ascii_digit() => out.push_unit(0),
            '0'..='9' if template => return Err(String::from("octal escape in template")),
            'x' => out.push_code(self.hex(2).ok_or("bad \\x escape")?),
            'u' => out.push_code(self.unicode().ok_or("bad \\u escape")?),
            // A line continuation.
            '\n' | '\u{2028}' | '\u{2029}' => {}
            '\r' => {
                if self.byte(0) == b'\n' {
                    self.i += 1;
                }
            }
            c => out.push_code(c as u32),
        }
        Ok(())
    }

    fn string(&mut self) -> R<Tok> {
        let q = self.byte(0);
        self.i += 1;
        let mut out = StrBuf::default();
        loop {
            let run = self.rest().find([q as char, '\\', '\n', '\r']).ok_or("unterminated string")?;
            out.push_str(&self.rest()[..run]);
            self.i += run + 1;
            match self.src.as_bytes()[self.i - 1] {
                b'\\' => self.escape(&mut out, false)?,
                c if c == q => return Ok(Tok::Str(out.finish())),
                _ => return Err(String::from("unterminated string")),
            }
        }
    }

    /// A template piece, after the opening backquote or the `}` of a value.
    pub fn template(&mut self) -> R<Tok> {
        let (mut cooked, mut raw) = (Some(StrBuf::default()), StrBuf::default());
        loop {
            let run = self.rest().find(['`', '\\', '$', '\r']).ok_or("unterminated template")?;
            let mut text = &self.rest()[..run];
            self.i += run + 1;
            match self.src.as_bytes()[self.i - 1] {
                c @ (b'`' | b'$') => {
                    let end = c == b'`' || self.byte(0) == b'{';
                    if !end {
                        text = &self.src[self.i - 1 - run..self.i];
                    }
                    raw.push_str(text);
                    if let Some(s) = &mut cooked {
                        s.push_str(text);
                    }
                    if end {
                        self.i += (c == b'$') as usize;
                        return Ok(Tok::Template(cooked.map(|s| s.finish()), raw.finish(), c == b'`'));
                    }
                }
                b'\r' => {
                    // Line ends are normalised to \n.
                    if self.byte(0) == b'\n' {
                        self.i += 1;
                    }
                    for s in [Some(&mut raw), cooked.as_mut()].into_iter().flatten() {
                        s.push_str(text);
                        s.push_unit(10);
                    }
                }
                _ => {
                    raw.push_str(text);
                    let at = self.i - 1;
                    let mut piece = StrBuf::default();
                    match (self.escape(&mut piece, true), &mut cooked) {
                        (Ok(()), Some(s)) => {
                            s.push_str(text);
                            s.push(&piece.finish());
                        }
                        // Allowed in tagged templates, which see the raw text.
                        (Err(_), _) => cooked = None,
                        _ => {}
                    }
                    raw.push_str(&self.src[at..self.i].replace("\r\n", "\n").replace('\r', "\n"));
                }
            }
        }
    }

    fn regex(&mut self) -> R<Tok> {
        let start = self.i + 1;
        let mut class = false;
        let mut esc = false;
        let end = self.src[start..]
            .char_indices()
            .find_map(|(k, c)| {
                match c {
                    '\n' | '\r' | '\u{2028}' | '\u{2029}' => return Some(None),
                    _ if esc => esc = false,
                    '\\' => esc = true,
                    '[' => class = true,
                    ']' => class = false,
                    '/' if !class => return Some(Some(k)),
                    _ => {}
                }
                None
            })
            .flatten()
            .ok_or("unterminated regular expression")?;
        self.i = start + end + 1;
        let f = self.i;
        while self.byte(0).is_ascii_alphanumeric() {
            self.i += 1;
        }
        Ok(Tok::Regex(JsStr::from(&self.src[start..start + end]), JsStr::from(&self.src[f..self.i])))
    }
}

pub fn is_id_start(c: char) -> bool {
    c == '$' || c == '_' || c.is_alphabetic()
}

fn is_id_part(c: char) -> bool {
    is_id_start(c) || c.is_alphanumeric() || c == '\u{200c}' || c == '\u{200d}' || is_mark(c)
}

/// Combining marks (Thai vowels and tones among them) continue names.
fn is_mark(c: char) -> bool {
    matches!(c as u32, 0x0300..=0x036f | 0x0e31 | 0x0e34..=0x0e3a | 0x0e47..=0x0e4e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use alloc::vec::Vec;

    fn lex(s: &str) -> R<Vec<Token>> {
        let mut l = Lexer { src: s, i: 0, library: false, module: false };
        let mut out: Vec<Token> = Vec::new();
        loop {
            let operand = matches!(out.last().map(|t| &t.tok), Some(Tok::Num(_) | Tok::Ident(..) | Tok::Punct(")")));
            out.push(l.next(!operand)?);
            if out.last().unwrap().tok == Tok::Eof {
                return Ok(out);
            }
        }
    }
    fn toks(s: &str) -> Vec<Tok> {
        lex(s).unwrap().into_iter().map(|t| t.tok).collect()
    }
    fn id(s: &str) -> Tok {
        Tok::Ident(JsStr::from(s), false)
    }

    #[test]
    fn numbers_strings_names() {
        assert_eq!(
            toks("0x1F 1_000 .5 1e3 2.5e-2 0b101 0o17 017 10n"),
            vec![
                Tok::Num(31.0),
                Tok::Num(1000.0),
                Tok::Num(0.5),
                Tok::Num(1000.0),
                Tok::Num(0.025),
                Tok::Num(5.0),
                Tok::Num(15.0),
                Tok::Num(15.0),
                Tok::BigInt("10".into()),
                Tok::Eof
            ]
        );
        assert_eq!(toks(r#"'a\nก\u{1F600}\x41' "q\"""#), vec![Tok::Str("a\nก😀A".into()), Tok::Str("q\"".into()), Tok::Eof]);
        assert_eq!(toks("ตัวแปร $x _y"), vec![id("ตัวแปร"), id("$x"), id("_y"), Tok::Eof]);
        assert_eq!(toks("a >>>= b ?. c ?? d"), vec![id("a"), Tok::Punct(">>>="), id("b"), Tok::Punct("?."), id("c"), Tok::Punct("??"), id("d"), Tok::Eof]);
        assert_eq!(toks("a?.5:1"), vec![id("a"), Tok::Punct("?"), Tok::Num(0.5), Tok::Punct(":"), Tok::Num(1.0), Tok::Eof]);
        assert_eq!(toks(r"\u0061b"), vec![Tok::Ident("ab".into(), true), Tok::Eof]);
    }

    #[test]
    fn templates_regexes_comments() {
        assert_eq!(toks("`a$b\\n`"), vec![Tok::Template(Some("a$b\n".into()), "a$b\\n".into(), true), Tok::Eof]);
        assert!(matches!(&toks("`a${")[..1], [Tok::Template(_, _, false)]));
        assert!(matches!(&toks("`\\u`")[0], Tok::Template(None, _, true)));
        assert!(matches!(&toks("x = /a[/]b/gi")[2], Tok::Regex(p, f) if **p == *"a[/]b" && **f == *"gi"));
        assert!(matches!(&toks("a / b")[1], Tok::Punct("/")));
        let t = lex("a // c\n/* x\n */ b").unwrap();
        assert!(t[1].nl);
        assert_eq!(toks("<!-- x\na\n--> y\nb").len(), 3);
    }

    #[test]
    fn errors() {
        for bad in ["'abc", "`abc", "/* x", "3in", "a \u{1}", "/abc", "'\\u12'", "0x", "'\\u{110000}'", "#", "\\x"] {
            assert!(lex(bad).is_err(), "{bad}");
        }
    }
}
